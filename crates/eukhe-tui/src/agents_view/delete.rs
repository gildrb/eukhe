use super::{
  mpsc, ActionUpdate, AgentsViewMode, AgentsViewRow, DaemonClient, DaemonCommand, RowKind,
  StatusTone, UiInput, Value,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PendingDelete {
  pub(super) identity: String,
  pub(super) stop: bool,
  pub(super) session_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DeleteAction {
  StopSubagent {
    active_session_id: String,
    child_id: String,
    name: String,
  },
  DeleteSubagent {
    active_session_id: String,
    child_id: String,
    name: String,
  },
  StopAgent {
    active_session_id: String,
    name: String,
  },
  DeleteSavedSession {
    session_path: String,
    name: String,
  },
}

impl DeleteAction {
  fn success(self) -> (String, Option<String>) {
    match self {
      DeleteAction::StopSubagent { name, .. } | DeleteAction::StopAgent { name, .. } => {
        (format!("Stopped {name}"), None)
      }
      DeleteAction::DeleteSubagent { name, .. } => (format!("Deleted {name}"), None),
      DeleteAction::DeleteSavedSession { name, session_path } => {
        (format!("Deleted session {name}"), Some(session_path))
      }
    }
  }

  fn fail_word(&self) -> &'static str {
    match self {
      DeleteAction::StopSubagent { .. } | DeleteAction::StopAgent { .. } => "Stop",
      DeleteAction::DeleteSubagent { .. } | DeleteAction::DeleteSavedSession { .. } => "Delete",
    }
  }

  pub(super) fn effect_happened(&self, response: &eukhe_types::daemon::DaemonResponse) -> bool {
    let field = match self {
      DeleteAction::StopSubagent { .. } => "cancelled",
      DeleteAction::DeleteSubagent { .. } => "deleted",
      DeleteAction::StopAgent { .. } => return true,
      DeleteAction::DeleteSavedSession { .. } => "ok",
    };
    response.data.as_ref().and_then(|data| data.get(field)) != Some(&Value::Bool(false))
  }
}

pub(super) fn no_effect_summary(data: Option<&serde_json::Value>) -> String {
  data
    .and_then(|data| {
      data
        .get("error")
        .or_else(|| data.get("reason"))
        .or_else(|| data.get("ok"))
        .or(Some(data))
    })
    .map_or_else(
      || "nothing changed".to_string(),
      |value| {
        value
          .as_str()
          .map_or_else(|| value.to_string(), str::to_string)
      },
    )
}

pub(super) fn spawn_delete_dispatch(
  client: &DaemonClient,
  ui_tx: mpsc::UnboundedSender<UiInput>,
  action: DeleteAction,
) -> tokio::task::JoinHandle<()> {
  let client = client.clone();
  tokio::spawn(async move {
    let request = match &action {
      DeleteAction::StopSubagent {
        active_session_id,
        child_id,
        ..
      } => DaemonCommand::CancelRlmChild {
        id: None,
        active_session_id: active_session_id.clone(),
        child_id: child_id.clone(),
        rest: serde_json::Map::default(),
      },
      DeleteAction::DeleteSubagent {
        active_session_id,
        child_id,
        ..
      } => DaemonCommand::DeleteRlmSubagent {
        id: None,
        active_session_id: active_session_id.clone(),
        child_id: child_id.clone(),
        rest: serde_json::Map::default(),
      },
      DeleteAction::StopAgent {
        active_session_id, ..
      } => DaemonCommand::Kill {
        id: None,
        active_session_id: active_session_id.clone(),
        rest: serde_json::Map::default(),
      },
      DeleteAction::DeleteSavedSession { session_path, .. } => DaemonCommand::DeleteSavedSession {
        id: None,
        active_session_id: None,
        session_path: session_path.clone(),
        rest: serde_json::Map::default(),
      },
    };
    let failure = |error: &dyn std::fmt::Display| {
      (
        format!("{} failed: {error}", action.fail_word()),
        StatusTone::Error,
        None,
      )
    };
    let (message, tone, deleted_saved_path) = match client.request(request).await {
      Ok(response) if !response.success => {
        failure(&response.error.as_deref().unwrap_or("the command failed"))
      }
      Ok(response) if !action.effect_happened(&response) => {
        // The wire ran but changed nothing: the status carries
        // what the wire said, never the button's hope.
        let summary = no_effect_summary(response.data.as_ref());
        (
          format!("{} did not change anything: {summary}", action.fail_word()),
          StatusTone::Warning,
          None,
        )
      }
      Ok(_) => {
        let (message, path) = action.success();
        (message, StatusTone::Muted, path)
      }
      Err(error) => failure(&error),
    };
    let _ = ui_tx.send(UiInput::Action(ActionUpdate::DeleteResult {
      message,
      tone,
      deleted_saved_path,
    }));
  })
}

impl AgentsViewMode {
  pub(super) fn confirm_delete_for_selected(&mut self, was_armed: Option<PendingDelete>) {
    let executes = was_armed.is_some_and(|pending| {
      self.rows.get(self.selected).is_some_and(|row| {
        row.identity == pending.identity && Self::delete_arm_word(row) == pending.stop
      })
    });
    if executes {
      if let Some(action) = self.delete_action_for_selected() {
        self.pending_delete_action = Some(action);
      }
    } else if let Some(pending) = self.delete_arm_target() {
      self.pending_delete = Some(pending);
    }
  }

  pub(super) fn delete_arm_target(&self) -> Option<PendingDelete> {
    let row = self.rows.get(self.selected)?;
    // Arming tests field presence, not the dispatch's string
    // conversion. A promoted child still needs its parent's session.
    let session_key = self.armed_session_key(row);
    let eligible = if row.summary.get("rlmChildId").is_some() {
      matches!(row.kind, RowKind::Agent | RowKind::Subagent) && session_key.is_some()
    } else {
      row.kind == RowKind::Agent && row.has_session_field()
    };
    if !eligible {
      return None;
    }
    Some(PendingDelete {
      identity: row.identity.clone(),
      stop: Self::delete_arm_word(row),
      session_key: session_key.map(str::to_string),
    })
  }

  fn child_parent_session_key<'a>(&'a self, row: &'a AgentsViewRow) -> Option<&'a str> {
    row
      .summary
      .get("parentActiveSessionId")
      .and_then(Value::as_str)
      .or_else(|| {
        crate::agents_view_forest::ancestor_rows(&self.rows, row.parent_identity.as_deref())
          .next()
          .and_then(|parent| parent.summary.get("activeSessionId"))
          .and_then(Value::as_str)
      })
  }

  pub(super) fn armed_session_key<'a>(&'a self, row: &'a AgentsViewRow) -> Option<&'a str> {
    if row.kind == RowKind::Subagent || row.summary.get("rlmChildId").is_some() {
      return self.child_parent_session_key(row);
    }
    row
      .summary
      .get("activeSessionId")
      .or_else(|| row.summary.get("sessionFile"))
      .and_then(Value::as_str)
  }

  pub(super) fn delete_arm_word(row: &AgentsViewRow) -> bool {
    if row.summary.get("rlmChildId").is_some() {
      row.section == crate::agents_view_state::Section::Running
    } else {
      row.summary.get("activeSessionId").is_some()
    }
  }

  pub(super) fn delete_action_for_selected(&self) -> Option<DeleteAction> {
    let row = self.rows.get(self.selected)?;
    let name = row.title.clone();
    // A promoted direct child (an Agent-kind row carrying rlmChildId)
    // rides the child arms with its own id.
    let child_id = row
      .summary
      .get("rlmChildId")
      .and_then(Value::as_str)
      .map(str::to_string);
    let active_session_id = row.summary.get("activeSessionId").and_then(Value::as_str);
    // Subagent rows (and promoted children) target the child through
    // the parent's live session.
    if let Some(child_id) = child_id {
      if row.kind == RowKind::SubagentSummary {
        return None;
      }
      let active_session_id = self.child_parent_session_key(row)?.to_string();
      if Self::delete_arm_word(row) {
        return Some(DeleteAction::StopSubagent {
          active_session_id,
          child_id,
          name,
        });
      }
      return Some(DeleteAction::DeleteSubagent {
        active_session_id,
        child_id,
        name,
      });
    }
    match row.kind {
      RowKind::SubagentSummary | RowKind::Subagent | RowKind::Code => None,
      RowKind::Agent => {
        if let Some(active_session_id) = active_session_id {
          Some(DeleteAction::StopAgent {
            active_session_id: active_session_id.to_string(),
            name,
          })
        } else {
          let session_path = row.summary.get("sessionFile")?.as_str()?.to_string();
          Some(DeleteAction::DeleteSavedSession { session_path, name })
        }
      }
    }
  }

  pub(super) fn take_delete_action(&mut self) -> Option<DeleteAction> {
    self.pending_delete_action.take()
  }

  pub(super) fn delete_result(
    &mut self,
    message: &str,
    tone: StatusTone,
    deleted_saved_path: Option<String>,
  ) {
    self.set_status_tone(message, tone);
    // A deleted saved row leaves the catalog by its own path (the
    // key the daemon deleted), never by the display name.
    if let Some(path) = deleted_saved_path {
      self.deleted_saved_paths.insert(path.clone());
      self.saved.retain(|saved| {
        saved
          .get("path")
          .and_then(Value::as_str)
          .is_none_or(|saved_path| saved_path != path)
      });
      self.rebuild_rows();
    }
  }
}
