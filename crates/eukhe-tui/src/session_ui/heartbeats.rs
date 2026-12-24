use eukhe_types::heartbeat_command::{parse_heartbeat_command, ParsedHeartbeatCommand};

use super::{
  parse_heartbeats, picker_viewport_rows, scope_heartbeats, sort_heartbeats, AgentView,
  DaemonCommand, Duration, HeartbeatAction, HeartbeatEntry, HeartbeatsPicker,
  HeartbeatsPickerAction, Map, SessionUi, Value, UI_REQUEST_TIMEOUT_MS,
};

const DEFAULT_DELIVERY_MODE: &str = "steer";

pub(crate) struct HeartbeatsUpdate {
  /// The refresh epoch this snapshot belongs to: a response older than
  /// the session's current epoch is stale and never overwrites a newer
  /// catalog.
  pub epoch: u64,
  pub heartbeats: Vec<HeartbeatEntry>,
  pub fetch_error: Option<super::RefreshError>,
}

impl SessionUi {
  pub(crate) async fn handle_heartbeat_command(&mut self, args: &str, view: &mut AgentView) {
    let command = match parse_heartbeat_command(args) {
      Ok(command) => command,
      Err(error) => {
        self.error_row(&format!("{error:#}"), view);
        return;
      }
    };
    let active_session_id = self.active_session_id.clone();
    let update = |action: &str| DaemonCommand::HeartbeatUpdate {
      id: None,
      active_session_id: active_session_id.clone(),
      action: Value::String(action.to_string()),
      rest: Map::default(),
    };
    let request = match &command {
      ParsedHeartbeatCommand::Status => DaemonCommand::HeartbeatGet {
        id: None,
        active_session_id,
        rest: Map::default(),
      },
      ParsedHeartbeatCommand::Set {
        schedule,
        instruction,
        delivery_mode,
      } => DaemonCommand::HeartbeatSet {
        id: None,
        active_session_id,
        schedule: schedule.clone(),
        prompt: instruction.clone(),
        delivery_mode: delivery_mode.map(|mode| Value::String(mode.to_string())),
        promote_owned_session: None,
        rest: Map::default(),
      },
      ParsedHeartbeatCommand::Pause => update("pause"),
      ParsedHeartbeatCommand::Resume => update("resume"),
      ParsedHeartbeatCommand::Clear => update("clear"),
    };
    let data = match self
      .bounded_request(Duration::from_millis(UI_REQUEST_TIMEOUT_MS), request)
      .await
    {
      Ok(data) => data,
      Err(error) => {
        self.error_row(&format!("{error:#}"), view);
        return;
      }
    };
    let heartbeat = data
      .get("heartbeat")
      .filter(|heartbeat| !heartbeat.is_null());
    let field = |name: &str| {
      heartbeat
        .and_then(|heartbeat| heartbeat.get(name))
        .and_then(Value::as_str)
        .map(crate::menu_panel::scrub_controls)
    };
    let next_run = field("nextRunAt").unwrap_or_else(|| "-".to_string());
    let text = match (&command, heartbeat) {
      (ParsedHeartbeatCommand::Status, Some(heartbeat)) => {
        // TS `showHeartbeat`: a plain text block, not a status.
        self.plain_row(&heartbeat_status_text(heartbeat), view);
        None
      }
      (ParsedHeartbeatCommand::Status, None) => Some("No active heartbeat".to_string()),
      (ParsedHeartbeatCommand::Set { .. }, _) => Some(format!(
        "Heartbeat set\nDelivery: {}\nNext run: {next_run}",
        field("deliveryMode").unwrap_or_else(|| DEFAULT_DELIVERY_MODE.to_string())
      )),
      // TS: a pause, resume or clear with no heartbeat changes
      // nothing, so it refreshes nothing either.
      (_, None) => {
        self.note("No active heartbeat", view);
        self.dirty = true;
        return;
      }
      (ParsedHeartbeatCommand::Pause, Some(_)) => Some("Heartbeat paused".to_string()),
      (ParsedHeartbeatCommand::Resume, Some(_)) => {
        Some(format!("Heartbeat resumed\nNext run: {next_run}"))
      }
      (ParsedHeartbeatCommand::Clear, Some(_)) => Some("Heartbeat cleared".to_string()),
    };
    if let Some(text) = text {
      self.note(&text, view);
    }
    self.spawn_heartbeat_refresh();
    self.dirty = true;
  }

  pub(super) async fn apply_heartbeats_picker_action(
    &mut self,
    action: HeartbeatsPickerAction,
    view: &mut AgentView,
  ) {
    match action {
      HeartbeatsPickerAction::None => {
        self.dirty = true;
      }
      HeartbeatsPickerAction::Close => {
        view.heartbeats_picker = None;
        self.focus_activity_dock(view);
        self.dirty = true;
      }
      HeartbeatsPickerAction::Manage {
        active_session_id,
        job_id,
        action,
      } => {
        self
          .run_heartbeat_manage(active_session_id, job_id, action, view)
          .await;
      }
    }
  }

  async fn run_heartbeat_manage(
    &mut self,
    active_session_id: String,
    job_id: String,
    action: HeartbeatAction,
    view: &mut AgentView,
  ) {
    let request = DaemonCommand::HeartbeatManage {
      id: None,
      active_session_id,
      job_id,
      action: Value::String(action.as_wire().to_string()),
      rest: Map::default(),
    };
    match self
      .bounded_request(Duration::from_millis(UI_REQUEST_TIMEOUT_MS), request)
      .await
    {
      Ok(data) => {
        match data
          .get("heartbeat")
          .and_then(crate::heartbeats_picker::parse_heartbeat_job)
        {
          Some(job) => {
            let stopped = action == HeartbeatAction::Stop;
            let job_id = job.id.clone();
            if let Some(picker) = view.heartbeats_picker.as_mut() {
              picker.apply_managed_job(job.clone(), stopped);
            }
            if stopped {
              self
                .heartbeat_catalog
                .retain(|entry| entry.job.id != job_id);
            } else if let Some(entry) = self
              .heartbeat_catalog
              .iter_mut()
              .find(|entry| entry.job.id == job_id)
            {
              entry.job = job;
            }
          }
          None => {
            if let Some(picker) = view.heartbeats_picker.as_mut() {
              picker.back_to_list();
            }
          }
        }
        self.sync_activity_dock(view);
        self.spawn_heartbeat_refresh();
        self.dirty = true;
      }
      Err(error) => {
        if let Some(picker) = view.heartbeats_picker.as_mut() {
          picker.set_action_error(format!("{error:#}"));
        }
        self.dirty = true;
      }
    }
  }

  fn scope_heartbeats(&self, heartbeats: Vec<HeartbeatEntry>) -> Vec<HeartbeatEntry> {
    scope_heartbeats(
      heartbeats,
      (!self.active_session_id.is_empty()).then_some(self.active_session_id.as_str()),
      (!self.session_id.is_empty()).then_some(self.session_id.as_str()),
      &[],
    )
  }

  pub(crate) async fn fetch_heartbeat_catalog(&mut self) {
    self.heartbeat_refresh_epoch += 1;
    let Ok(data) = self
      .bounded_request(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        DaemonCommand::HeartbeatsList {
          id: None,
          active_session_id: None,
          rest: Map::default(),
        },
      )
      .await
    else {
      return;
    };
    let mut heartbeats = self.scope_heartbeats(parse_heartbeats(&data));
    sort_heartbeats(&mut heartbeats);
    self.heartbeat_catalog = heartbeats;
  }

  pub(crate) fn spawn_heartbeat_refresh(&mut self) {
    if self.heartbeat_refresh_in_flight {
      self.heartbeat_refresh_queued = true;
      return;
    }
    self.heartbeat_refresh_in_flight = true;
    let updates = self.heartbeat_updates.clone();
    let client = self.client.clone();
    let epoch = self.heartbeat_refresh_epoch;
    tokio::spawn(async move {
      let request = DaemonCommand::HeartbeatsList {
        id: None,
        active_session_id: None,
        rest: Map::default(),
      };
      let (heartbeats, fetch_error) = match super::bounded_refresh(
        Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
        client.request_ok(request),
      )
      .await
      {
        Ok(data) => (parse_heartbeats(&data), None),
        Err(error) => (Vec::new(), Some(error)),
      };
      let _ = updates.send(HeartbeatsUpdate {
        epoch,
        heartbeats,
        fetch_error,
      });
    });
  }

  pub(crate) fn apply_heartbeat_update(&mut self, update: HeartbeatsUpdate, view: &mut AgentView) {
    // The refresh slot frees whether the response landed, failed, or
    // timed out; a burst's queued refresh runs next.
    self.heartbeat_refresh_in_flight = false;
    let queued = std::mem::take(&mut self.heartbeat_refresh_queued);
    // A response from an older refresh never overwrites the newer
    // catalog (an in-flight refresh raced a fresher epoch).
    if update.epoch < self.heartbeat_refresh_epoch {
      if queued {
        self.spawn_heartbeat_refresh();
      }
      return;
    }
    if let Some(error) = update.fetch_error {
      if let Some(picker) = view.heartbeats_picker.as_mut() {
        picker.set_fetch_error(Some(error.to_string()));
      }
      self.dirty = true;
    } else {
      let mut heartbeats = self.scope_heartbeats(update.heartbeats);
      sort_heartbeats(&mut heartbeats);
      self.heartbeat_catalog.clone_from(&heartbeats);
      if let Some(picker) = view.heartbeats_picker.as_mut() {
        picker.apply_catalog(heartbeats, None);
      }
      self.sync_activity_dock(view);
      self.dirty = true;
    }
    if queued {
      self.spawn_heartbeat_refresh();
    }
  }

  pub(crate) fn open_heartbeats_view(&mut self, view: &mut AgentView) {
    self.subagents_focused = false;
    self.activity_group = crate::chrome::ActivityGroup::Heartbeats;
    view.heartbeats_picker = Some(HeartbeatsPicker::new(
      self.heartbeat_catalog.clone(),
      None,
      None,
      picker_viewport_rows(view.terminal_rows()),
    ));
    self.spawn_heartbeat_refresh();
    self.dirty = true;
  }
}

pub(super) fn paused_heartbeat_count(heartbeats: &[HeartbeatEntry]) -> usize {
  heartbeats
    .iter()
    .filter(|entry| entry.job.status == crate::heartbeats_picker::JobStatus::Paused)
    .count()
}

fn heartbeat_status_text(heartbeat: &Value) -> String {
  let text = |field: &str| {
    heartbeat
      .get(field)
      .and_then(Value::as_str)
      .map(crate::menu_panel::scrub_controls)
  };
  let time = |field: &str| {
    text(field).map_or_else(
      || "-".to_string(),
      |value| crate::heartbeats_picker::format_timestamp(&value),
    )
  };
  let schedule = heartbeat
    .get("schedule")
    .and_then(|schedule| schedule.get("expression"))
    .and_then(Value::as_str)
    .map_or_default(crate::menu_panel::scrub_controls);
  let mut lines = vec![
    "Heartbeat".to_string(),
    String::new(),
    format!("Status: {}", text("status").unwrap_or_default()),
    format!("Every: {schedule}"),
    format!(
      "Delivery: {}",
      text("deliveryMode").unwrap_or_else(|| DEFAULT_DELIVERY_MODE.to_string())
    ),
    format!("Instruction: {}", text("prompt").unwrap_or_default()),
    format!("Next: {}", time("nextRunAt")),
    format!("Last: {}", time("lastRunAt")),
    format!(
      "Runs: {}",
      heartbeat
        .get("runCount")
        .and_then(Value::as_u64)
        .unwrap_or_default()
    ),
  ];
  if let Some(error) = text("lastError") {
    lines.push(format!("Error: {error}"));
  }
  lines.join("\n")
}
