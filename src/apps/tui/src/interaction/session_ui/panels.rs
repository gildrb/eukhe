use super::{
  mpsc, paused_heartbeat_count, tray_loop_label, AgentView, AgentsUpdate, BashActivityUpdate,
  ChatViewUpdate, CommandCatalogUpdate, DaemonCommand, DockFocusSource, FactoryUpdate,
  HeartbeatsUpdate, InfoContent, Map, SessionUi, Value,
};

pub(crate) struct ActivityUpdates {
  pub heartbeats: mpsc::UnboundedSender<HeartbeatsUpdate>,
  pub bash: mpsc::UnboundedSender<BashActivityUpdate>,
  pub factory: mpsc::UnboundedSender<FactoryUpdate>,
  pub workflows: mpsc::UnboundedSender<super::WorkflowUpdate>,
  pub commands: mpsc::UnboundedSender<CommandCatalogUpdate>,
  pub chat_view: mpsc::UnboundedSender<ChatViewUpdate>,
  pub memory_tree: mpsc::UnboundedSender<super::MemoryTreeUpdate>,
  pub agent_messages: mpsc::UnboundedSender<AgentsUpdate>,
  pub dictation: mpsc::UnboundedSender<crate::input::dictation::DictationUpdate>,
}

impl SessionUi {
  pub(super) async fn subscribe_roster(&mut self) {
    let snapshot = self
      .client
      .request(DaemonCommand::RosterSubscribe {
        id: None,
        rest: Map::default(),
      })
      .await;
    if let Ok(response) = snapshot {
      if response.success {
        self.roster = response
          .data
          .as_ref()
          .and_then(|data| data.get("roster"))
          .and_then(Value::as_array)
          .cloned()
          .unwrap_or_default();
      }
    }
  }

  pub(super) fn apply_roster_update(
    &mut self,
    changed: Vec<Value>,
    removed: Vec<String>,
    resync: bool,
    view: &mut AgentView,
  ) {
    let refresh_workers = resync
      || changed.iter().any(|row| self.is_own_row(row))
      || self
        .roster
        .iter()
        .find(|row| self.is_own_row(row))
        .and_then(|row| row.get("agentId")?.as_str())
        .is_some_and(|id| {
          removed.iter().any(|removed_id| removed_id == id)
            || changed
              .iter()
              .any(|row| row.get("agentId").and_then(Value::as_str) == Some(id))
        });
    crate::agents::agents_view_state::update_roster(&mut self.roster, changed, removed, resync);
    if refresh_workers {
      self.sync_workers(view);
    }
  }

  pub(super) fn family_identity(&self) -> crate::agents::subagents::SessionIdentity {
    crate::agents::subagents::SessionIdentity::new(
      (!self.active_session_id.is_empty()).then(|| self.active_session_id.clone()),
      (!self.session_id.is_empty()).then(|| self.session_id.clone()),
      self.session_file.clone(),
    )
  }

  pub(super) fn update_subagent_summary(&mut self, view: &mut AgentView) {
    let identity = self.family_identity();
    view.chrome.cost_usd = crate::agents::subagents::family_cost(&self.roster, &identity);
    view.quota_park = self
      .own_summary()
      .and_then(|summary| summary.get("quotaPark"))
      .and_then(|park| {
        <crate::status::activity::QuotaPark as serde::Deserialize>::deserialize(park).ok()
      });
    view.waiting_on = self.own_waiting_on();
    let (anchor, anchor_ms) = crate::agents::agents_panel::clock_anchor();
    let bash = crate::panels::bash_view::parse_bash_activities(&self.bash_activities);
    view.agents_panel = crate::agents::agents_panel::AgentsPanel::build(
      &self.roster,
      &identity,
      &crate::agents::agents_panel::PanelSources {
        bash: &bash,
        workflows: &self.workflow_lane.runs,
        workers: &self.workers,
        direct_tasks: view
          .waiting_on
          .as_ref()
          .map_or(0, |waiting| waiting.subagents as usize),
        pending_reports: self
          .own_summary()
          .and_then(|summary| summary.get("pendingChildReports"))
          .and_then(Value::as_u64)
          .and_then(|count| usize::try_from(count).ok())
          .unwrap_or_default(),
        session_jobs: view
          .waiting_on
          .as_ref()
          .map_or(&[], |waiting| waiting.jobs.as_slice()),
      },
      anchor,
      anchor_ms,
    );
    self.family_generation = self.family_generation.wrapping_add(1);
    self.sync_activity_dock(view);
    if let Some(bash_view) = view.bash_view.as_mut() {
      bash_view.apply_activities(crate::panels::bash_view::parse_bash_activities(
        &self.bash_activities,
      ));
    }
    self.refresh_agent_mentions(view);
  }

  fn is_own_row(&self, row: &Value) -> bool {
    row
      .get("summary")
      .and_then(|summary| summary.get("activeSessionId"))
      .and_then(Value::as_str)
      == Some(self.active_session_id.as_str())
  }

  pub(super) fn own_summary(&self) -> Option<&Value> {
    self
      .roster
      .iter()
      .find(|row| self.is_own_row(row))?
      .get("summary")
  }

  fn own_waiting_on(&self) -> Option<crate::status::activity::WaitingOn> {
    self
      .own_summary()
      .and_then(|summary| summary.get("waitingOn"))
      .and_then(|waiting| {
        <crate::status::activity::WaitingOn as serde::Deserialize>::deserialize(waiting).ok()
      })
  }

  pub(super) fn own_accounts(&self) -> std::collections::BTreeMap<String, String> {
    self
      .own_summary()
      .and_then(|summary| summary.get("accounts"))
      .and_then(|accounts| {
        <std::collections::BTreeMap<String, String> as serde::Deserialize>::deserialize(accounts)
          .ok()
      })
      .unwrap_or_default()
  }

  fn activity_dock_state(&self, view: &AgentView) -> crate::status::chrome::ActivityDock {
    let loop_label = tray_loop_label(
      &self.loop_view.status,
      crate::agents::agents_view_state::now_ms(),
    );
    let bash_rows = crate::panels::bash_view::parse_bash_activities(&self.bash_activities);
    let bash_running = bash_rows
      .iter()
      .filter(|activity| activity.running())
      .count();
    let factory_runs = crate::panels::factory_view::parse_factory_runs(&self.factory_graph)
      .iter()
      .filter(|run| run.is_live())
      .count();
    crate::status::chrome::ActivityDock {
      subagents_running_direct: view.agents_panel.running_direct,
      subagents_running_nested: view.agents_panel.running_nested,
      subagents_queued: view.agents_panel.queued,
      pending_child_reports: view.agents_panel.pending_reports,
      heartbeats: self.heartbeat_catalog.len(),
      heartbeats_paused: paused_heartbeat_count(&self.heartbeat_catalog),
      bash_running,
      jobs_running: view
        .waiting_on
        .as_ref()
        .map_or(0, |waiting| waiting.jobs.len()),
      factory_runs,
      factory_group: self.factory_activity_supported(),
      workflow_runs: crate::panels::workflow_view::running_runs(&self.workflow_lane.runs),
      workflow_group: self.workflow_activity_supported(),
      loop_label,
      selected: self.activity_group,
      focused: self.subagents_focused,
    }
  }

  pub(super) fn focus_subagents_summary(
    &mut self,
    source: &DockFocusSource,
    view: &mut AgentView,
  ) -> bool {
    if self.tray_override(view).is_some() {
      return false;
    }
    match source {
      DockFocusSource::PromptDown => {
        self.activity_group = crate::status::chrome::ActivityGroup::Subagents;
      }
      DockFocusSource::Shortcut => {}
    }
    self.subagents_focused = true;
    self.sync_activity_dock_focus(view);
    true
  }

  pub(super) fn open_scoped_agents_view(&mut self, view: &mut AgentView) {
    self.subagents_focused = false;
    self.sync_activity_dock_focus(view);
    self.scoped_agents_view = Some(crate::agents::agents_view::AgentsViewScope {
      active_session_id: Some(self.active_session_id.clone()),
      session_id: Some(self.session_id.clone()),
      session_name: self.session_name.clone(),
    });
    self.open_agents_view = true;
    self.exit_requested = true;
    self.dirty = true;
  }

  pub(super) fn open_dock_group_view(&mut self, view: &mut AgentView) {
    match self.activity_group {
      crate::status::chrome::ActivityGroup::Subagents => {
        if self.return_to_agents_view {
          self.open_scoped_agents_view(view);
        } else {
          self.subagents_focused = false;
          self.note(
                        "The agents view needs a daemon-hosted session; start normally (without --no-session) to browse sessions",
                        view,
                    );
        }
      }
      crate::status::chrome::ActivityGroup::Heartbeats => {
        self.open_heartbeats_view(view);
      }
      crate::status::chrome::ActivityGroup::Bash => {
        self.open_bash_view(view);
      }
      crate::status::chrome::ActivityGroup::Factory => {
        self.open_factory_page(view);
      }
      crate::status::chrome::ActivityGroup::Workflow => {
        self.open_workflows_page(view);
      }
    }
  }

  pub(super) fn open_info_panel(
    &mut self,
    view: &mut AgentView,
    title: Option<String>,
    content: InfoContent,
  ) {
    view.info_panel = Some(crate::panels::info_panel::InfoPanel::new(title, content));
    self.dirty = true;
  }

  pub(crate) fn sync_activity_dock(&mut self, view: &mut AgentView) {
    let dock = self.activity_dock_state(view);
    if view.chrome.activity.as_ref() != Some(&dock) {
      view.chrome.activity = Some(dock);
      self.dirty = true;
    }
    self.sync_activity_dock_focus(view);
  }

  pub(crate) fn sync_activity_dock_focus(&mut self, view: &mut AgentView) {
    let Some(dock) = view.chrome.activity.as_mut() else {
      return;
    };
    if self.subagents_focused && !dock.groups().contains(&self.activity_group) {
      self.activity_group = dock.step(
        self.activity_group,
        crate::status::chrome::ActivityDirection::Prev,
      );
    }
    let loop_label = tray_loop_label(
      &self.loop_view.status,
      crate::agents::agents_view_state::now_ms(),
    );
    if dock.selected != self.activity_group
      || dock.focused != self.subagents_focused
      || dock.loop_label != loop_label
    {
      dock.selected = self.activity_group;
      dock.focused = self.subagents_focused;
      dock.loop_label = loop_label;
      self.dirty = true;
    }
  }
}

#[cfg(test)]
mod navigation_tests;

pub(crate) fn pop_superseded_attempt_row(
  view: &mut AgentView,
) -> Option<crate::transcript::chat::ChatEntry> {
  if view
    .chat
    .last()
    .is_some_and(crate::transcript::snapshot::is_superseded_attempt_row)
  {
    view.pop_chat_entry()
  } else {
    None
  }
}

#[cfg(test)]
mod activity_dock_counts_tests;

#[cfg(test)]
mod retry_collapse_tests;
