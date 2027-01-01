use serde_json::Value;

use super::{
  ActionUpdate, AgentsViewMode, AgentsViewRow, Composer, DaemonClient, StatusTone, UiInput,
};
use crate::agents::agents_view_forest::{RowKind, SessionTarget};
use crate::input::editor::Editor;
use eukhe_client::daemon_client::CommandFailed;
use eukhe_types::daemon::DaemonCommand;
use tokio::sync::mpsc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Rename {
  pub(super) target: RenameTarget,
  pub(super) name: String,
}

pub(super) struct RenameComposer {
  pub(super) target: RenameTarget,
  pub(super) editor: Editor,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RenameTarget {
  Live { active_session_id: String },
  Saved { session_path: String },
}

impl From<SessionTarget<'_>> for RenameTarget {
  fn from(target: SessionTarget<'_>) -> Self {
    match target {
      SessionTarget::Live(id) => Self::Live {
        active_session_id: id.to_string(),
      },
      SessionTarget::Saved(path) => Self::Saved {
        session_path: path.to_string(),
      },
    }
  }
}

impl AgentsViewMode {
  fn rename_row(&self) -> Option<&AgentsViewRow> {
    self
      .rows
      .get(self.selected)
      .filter(|row| matches!(row.kind, RowKind::Agent | RowKind::Subagent))
  }

  fn rename_target_of(row: &AgentsViewRow) -> Option<(SessionTarget<'_>, &str)> {
    let target = SessionTarget::from_summary(&row.summary)?;
    Some((
      target,
      row
        .summary
        .get("sessionName")
        .and_then(Value::as_str)
        .unwrap_or_default(),
    ))
  }

  pub(super) fn rename_target(&self) -> Option<(SessionTarget<'_>, &str)> {
    self.rename_row().and_then(Self::rename_target_of)
  }

  pub(super) fn enter_rename_mode(&mut self) {
    let Some(row) = self.rename_row() else {
      return;
    };
    let Some((target, name)) = Self::rename_target_of(row) else {
      self.set_status_tone("This session cannot be renamed", StatusTone::Warning);
      return;
    };
    let mut editor = Editor::new();
    editor.set_keybindings(self.keybindings.clone());
    editor.set_text(name);
    editor.clear_autocomplete_provider();
    self.composer = Composer::Rename(Box::new(RenameComposer {
      target: target.into(),
      editor,
    }));
  }

  pub(super) fn handle_rename_key(&mut self, mut rename: Box<RenameComposer>, key: &str) {
    if self.keybindings.matches(key, "tui.select.cancel") {
      return;
    }
    match Composer::submitted(&mut rename.editor, key) {
      Some(name) if !name.is_empty() => {
        self.set_status_tone("Renaming agent...", StatusTone::Muted);
        self.pending_rename = Some(Rename {
          target: rename.target,
          name,
        });
      }
      Some(_) => {}
      None => self.composer = Composer::Rename(rename),
    }
  }

  pub(super) fn rename_result(&mut self, rename: Rename, outcome: Result<(), CommandFailed>) {
    match outcome {
      Ok(()) => {
        if matches!(&self.composer, Composer::Reply(reply) if reply.in_flight.is_some()) {
          self.disarm_reply();
        }
        self.set_status_tone(&format!("Renamed to {}", rename.name), StatusTone::Muted);
        if let RenameTarget::Saved { session_path } = rename.target {
          if let Some(saved) = self
            .saved
            .iter_mut()
            .find(|saved| saved.get("path").and_then(Value::as_str) == Some(session_path.as_str()))
          {
            saved["name"] = serde_json::json!(rename.name);
          }
          self.rebuild_rows();
        }
      }
      Err(error) => {
        if let Composer::Reply(reply) = &mut self.composer {
          reply.restore_in_flight();
        }
        self.set_status_tone(
          &format!("Failed to rename agent: {error}"),
          StatusTone::Error,
        );
      }
    }
  }
}

pub(super) fn spawn_rename_dispatch(
  client: &DaemonClient,
  ui_tx: mpsc::UnboundedSender<UiInput>,
  rename: Rename,
) -> tokio::task::JoinHandle<()> {
  let client = client.clone();
  tokio::spawn(async move {
    let request = match &rename.target {
      RenameTarget::Live { active_session_id } => DaemonCommand::Rename {
        id: None,
        active_session_id: active_session_id.clone(),
        name: rename.name.clone(),
        renamed_by: None,
        rest: serde_json::Map::default(),
      },
      RenameTarget::Saved { session_path } => DaemonCommand::RenameSavedSession {
        id: None,
        active_session_id: None,
        session_path: session_path.clone(),
        name: rename.name.clone(),
        rest: serde_json::Map::default(),
      },
    };
    let outcome = CommandFailed::check(client.request(request).await).map(drop);
    let _ = ui_tx.send(UiInput::Action(ActionUpdate::RenameResult {
      rename,
      outcome,
    }));
  })
}
