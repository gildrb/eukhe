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
  pub dictation: mpsc::UnboundedSender<crate::dictation::DictationUpdate>,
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
  ) {
    crate::agents_view_state::update_roster(&mut self.roster, changed, removed, resync);
  }

  pub(super) fn family_identity(&self) -> crate::subagents::SessionIdentity {
    crate::subagents::SessionIdentity::new(
      (!self.active_session_id.is_empty()).then(|| self.active_session_id.clone()),
      (!self.session_id.is_empty()).then(|| self.session_id.clone()),
      self.session_file.clone(),
    )
  }

  pub(super) fn update_subagent_summary(&mut self, view: &mut AgentView) {
    let identity = self.family_identity();
    self.sync_workers(view);
    self.subagent_counts = crate::subagents::count_descendants(&self.roster, &identity);
    view.chrome.cost_usd = crate::subagents::family_cost(&self.roster, &identity);
    view.quota_park = self
      .own_summary()
      .and_then(|summary| summary.get("quotaPark"))
      .and_then(|park| <crate::activity::QuotaPark as serde::Deserialize>::deserialize(park).ok());
    view.waiting_on = self.own_waiting_on();
    let (anchor, anchor_ms) = crate::agents_panel::clock_anchor();
    let bash = crate::bash_view::parse_bash_activities(&self.bash_activities);
    view.agents_panel = crate::agents_panel::AgentsPanel::build(
      &self.roster,
      &identity,
      &crate::agents_panel::PanelSources {
        bash: &bash,
        workflows: &self.workflow_lane.runs,
        workers: &self.workers,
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
      bash_view.apply_activities(crate::bash_view::parse_bash_activities(
        &self.bash_activities,
      ));
    }
    self.refresh_agent_mentions(view);
  }

  fn own_summary(&self) -> Option<&Value> {
    self
      .roster
      .iter()
      .filter_map(|row| row.get("summary"))
      .find(|summary| {
        summary.get("activeSessionId").and_then(Value::as_str)
          == Some(self.active_session_id.as_str())
      })
  }

  fn own_waiting_on(&self) -> Option<crate::activity::WaitingOn> {
    self
      .own_summary()
      .and_then(|summary| summary.get("waitingOn"))
      .and_then(|waiting| {
        <crate::activity::WaitingOn as serde::Deserialize>::deserialize(waiting).ok()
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

  pub(super) fn activity_dock_state(&self) -> crate::chrome::ActivityDock {
    let loop_label = tray_loop_label(&self.loop_view.status, crate::agents_view_state::now_ms());
    let bash_rows = crate::bash_view::parse_bash_activities(&self.bash_activities);
    let bash_running = bash_rows
      .iter()
      .filter(|activity| activity.running())
      .count();
    let factory_runs = crate::factory_view::parse_factory_runs(&self.factory_graph)
      .iter()
      .filter(|run| run.is_live())
      .count();
    crate::chrome::ActivityDock {
      subagents_running_direct: self.subagent_counts.running_direct,
      subagents_running_nested: self.subagent_counts.running_nested,
      subagents_queued: self.subagent_counts.queued,
      heartbeats: self.heartbeat_catalog.len(),
      heartbeats_paused: paused_heartbeat_count(&self.heartbeat_catalog),
      bash_running,
      jobs_running: self
        .own_waiting_on()
        .map_or(0, |waiting| waiting.jobs.len()),
      factory_runs,
      factory_group: self.factory_activity_supported(),
      workflow_runs: crate::workflow_view::running_runs(&self.workflow_lane.runs),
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
        self.activity_group = crate::chrome::ActivityGroup::Subagents;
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
    self.scoped_agents_view = Some(crate::agents_view::AgentsViewScope {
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
      crate::chrome::ActivityGroup::Subagents => {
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
      crate::chrome::ActivityGroup::Heartbeats => {
        self.open_heartbeats_view(view);
      }
      crate::chrome::ActivityGroup::Bash => {
        self.open_bash_view(view);
      }
      crate::chrome::ActivityGroup::Factory => {
        self.open_factory_page(view);
      }
      crate::chrome::ActivityGroup::Workflow => {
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
    view.info_panel = Some(crate::info_panel::InfoPanel::new(title, content));
    self.dirty = true;
  }

  pub(crate) fn sync_activity_dock(&mut self, view: &mut AgentView) {
    let dock = self.activity_dock_state();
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
      self.activity_group = dock.step(self.activity_group, crate::chrome::ActivityDirection::Prev);
    }
    let loop_label = tray_loop_label(&self.loop_view.status, crate::agents_view_state::now_ms());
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
#[path = "panels/navigation_tests.rs"]
mod navigation_tests;

pub(crate) fn pop_superseded_attempt_row(view: &mut AgentView) -> Option<crate::chat::ChatEntry> {
  if view
    .chat
    .last()
    .is_some_and(crate::snapshot::is_superseded_attempt_row)
  {
    view.pop_chat_entry()
  } else {
    None
  }
}

#[cfg(test)]
mod activity_dock_counts_tests {
  use super::paused_heartbeat_count;
  use crate::heartbeats_picker::{parse_heartbeat_job, HeartbeatEntry};
  use serde_json::json;

  fn entry(job_json: &serde_json::Value) -> HeartbeatEntry {
    HeartbeatEntry {
      job: parse_heartbeat_job(job_json).expect("job parses"),
      session_name: None,
      first_message: None,
    }
  }

  fn job(id: &str, status: &str) -> serde_json::Value {
    json!({
        "id": id,
        "status": status,
        "source": "heartbeat",
        "activeSessionId": "live-1",
        "sessionId": "sess-1",
        "schedule": {"kind": "interval", "expression": "every 30m"},
    })
  }

  #[test]
  fn dock_counts_heartbeats_and_paused() {
    let labeled = entry(&job("labeled", "active"));
    let mut unlabeled = job("unlabeled", "active");
    unlabeled["label"] = serde_json::Value::Null;
    let unlabeled = entry(&unlabeled);
    let paused = entry(&job("b", "paused"));
    let catalog = vec![labeled, unlabeled, paused];
    assert_eq!(catalog.len(), 3);
    assert_eq!(paused_heartbeat_count(&catalog), 1);
    let active = vec![entry(&job("a", "active")), entry(&job("c", "active"))];
    assert_eq!(paused_heartbeat_count(&active), 0);
  }

  #[test]
  fn dock_heartbeats_scope_to_the_current_session_only() {
    let own = entry(&job("own", "active"));
    let mut child = job("child", "active");
    child["activeSessionId"] = json!("child-live");
    child["sessionId"] = json!("sess-child");
    let child = entry(&child);
    let scoped = crate::heartbeats_picker::scope_heartbeats(
      vec![own, child],
      Some("live-1"),
      Some("sess-1"),
      &[],
    );
    assert_eq!(scoped.len(), 1);
    assert_eq!(scoped[0].job.id, "own");
  }

  #[test]
  fn dock_bash_counts_only_running_runs() {
    let activities = crate::bash_view::parse_bash_activities(&json!({"activities": [
        {"id":"a","command":"sleep 1","status":"running"},
        {"id":"b","command":"echo hi","status":"finished","exitCode":0},
        {"id":"c","command":"sleep 2","status":"running"},
    ]}));
    let running = activities
      .iter()
      .filter(|activity| activity.running())
      .count();
    assert_eq!(running, 2, "finished runs never inflate the indicator");
    assert_eq!(activities.len(), 3);
  }
}

#[cfg(test)]
mod retry_collapse_tests {
  use super::pop_superseded_attempt_row;
  use crate::chat::{ChatEntry, StatusKind};
  use crate::theme::{ColorMode, Theme};
  use crate::view::AgentView;

  fn view_with(entries: Vec<ChatEntry>) -> AgentView {
    let mut view = AgentView::new(Theme::builtin("forge", ColorMode::TrueColor));
    for entry in entries {
      view.push_entry(entry);
    }
    view
  }

  fn failed_attempt(text: &str) -> ChatEntry {
    ChatEntry::Assistant(Box::new(crate::chat::AssistantMessage {
      blocks: Vec::new(),
      has_tool_calls: false,
      streaming: false,
      error: Some(format!("Error: {text}")),
      aborted: false,
    }))
  }

  fn aborted_attempt() -> ChatEntry {
    ChatEntry::Assistant(Box::new(crate::chat::AssistantMessage {
      blocks: Vec::new(),
      has_tool_calls: false,
      streaming: false,
      error: Some("Operation aborted".to_string()),
      aborted: true,
    }))
  }

  #[test]
  fn pops_only_the_superseded_failed_attempt() {
    let mut view = view_with(vec![
      ChatEntry::User {
        text: "hi".to_string(),
      },
      failed_attempt("429 Too many concurrent requests"),
    ]);
    assert_eq!(
      pop_superseded_attempt_row(&mut view),
      Some(failed_attempt("429 Too many concurrent requests"))
    );
    assert_eq!(view.chat_len(), 1, "only the user row remains");
    assert_eq!(pop_superseded_attempt_row(&mut view), None);

    let mut view = view_with(vec![aborted_attempt()]);
    assert_eq!(pop_superseded_attempt_row(&mut view), None);

    let mut view = view_with(vec![ChatEntry::Assistant(Box::new(
      crate::chat::AssistantMessage {
        blocks: Vec::new(),
        has_tool_calls: true,
        streaming: false,
        error: Some("Error: mid-run failure".to_string()),
        aborted: false,
      },
    ))]);
    assert_eq!(pop_superseded_attempt_row(&mut view), None);

    let mut view = view_with(vec![ChatEntry::Status {
      text: "Recovered after 2 retries: provider down".to_string(),
      kind: StatusKind::Info,
    }]);
    assert_eq!(pop_superseded_attempt_row(&mut view), None);
  }
}
