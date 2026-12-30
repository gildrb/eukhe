use eukhe_types::cvar::{parse_list, render_list, Command};
use eukhe_types::daemon::{CvarFailureData, CvarReply, CvarValue};

use super::{
  AgentView, DaemonCommand, Duration, Map, SessionUi, StatusKind, Value, UI_REQUEST_TIMEOUT_MS,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CvarLineTarget {
  Session,
  Global,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum CvarLineFailure {
  #[error(
        "timed out after {}ms waiting for the Eukhe daemon response",
        timeout.as_millis()
    )]
  TimedOut { timeout: Duration },
  #[error("{0:#}")]
  Request(#[source] anyhow::Error),
  #[error(
        "{}",
        error
            .as_deref()
            .or_else(|| data.as_ref().map(|data| data.message.as_str()))
            .unwrap_or("unknown error")
    )]
  Rejected {
    error: Option<String>,
    data: Option<CvarFailureData>,
  },
  #[error("invalid cvar reply: {0}")]
  Malformed(#[source] serde_json::Error),
}

fn value_text(value: &Value) -> String {
  match value {
    Value::String(text) => text.clone(),
    Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => {
      value.to_string()
    }
  }
}

impl SessionUi {
  pub(crate) async fn send_cvar_line(
    &self,
    line: &str,
    target: CvarLineTarget,
  ) -> Result<CvarReply, CvarLineFailure> {
    let command = DaemonCommand::Cvar {
      id: None,
      active_session_id: self.active_session_id.clone(),
      line: line.to_string(),
      global: target == CvarLineTarget::Global,
      rest: Map::default(),
    };
    let timeout = Duration::from_millis(UI_REQUEST_TIMEOUT_MS);
    let response = tokio::time::timeout(timeout, self.client.request(command))
      .await
      .map_err(|_| CvarLineFailure::TimedOut { timeout })?
      .map_err(CvarLineFailure::Request)?;
    if !response.success {
      return Err(CvarLineFailure::Rejected {
        error: response.error,
        data: response
          .data
          .and_then(|data| serde_json::from_value(data).ok()),
      });
    }
    serde_json::from_value(response.data.unwrap_or(Value::Null)).map_err(CvarLineFailure::Malformed)
  }

  pub(crate) async fn run_cvar_line(
    &mut self,
    line: &str,
    target: CvarLineTarget,
    view: &mut AgentView,
  ) -> Option<CvarReply> {
    match self.send_cvar_line(line, target).await {
      Ok(reply) => {
        if let Some(show) = reply
          .values
          .iter()
          .find(|value| value.id == "terminal.showSpeed")
          .and_then(|value| value.value.as_bool())
        {
          view.show_speed = show;
          self.sync_speed(view);
        }
        let value_of = |id: &str| {
          reply
            .values
            .iter()
            .find(|value| value.id == id)
            .map(|value| &value.value)
        };
        if let Some(mode) = value_of("terminal.pinnedAgents").and_then(Value::as_str) {
          view.pinned_agents = crate::agents::agents_panel::PinnedAgents::parse(mode);
        }
        if let Some(secs) = value_of("terminal.stuckAfterSecs").and_then(Value::as_u64) {
          view.stuck_after_secs = secs;
        }
        if let Some(mode) = value_of("budget.limits").and_then(Value::as_str) {
          view.chrome.limits_on = mode == "on";
        }
        let shown = parse_list(line).ok().and_then(|commands| {
          if let [Command::Set { id, .. } | Command::Toggle { id }] = commands.as_slice() {
            reply
              .values
              .iter()
              .find(|value| value.id == *id)
              .map(|CvarValue { id, value }| format!("{id} = {}", value_text(value)))
          } else {
            None
          }
        });
        let scope = match target {
          CvarLineTarget::Session => "",
          CvarLineTarget::Global => " (global)",
        };
        self.plain_row(
          &format!("{}{scope}", shown.as_deref().unwrap_or(line)),
          view,
        );
        Some(reply)
      }
      Err(failure) => {
        self.error_row(&failure.to_string(), view);
        None
      }
    }
  }

  pub(super) async fn handle_cvar_command(&mut self, name: &str, args: &str, view: &mut AgentView) {
    let (args, target) = match args.strip_prefix("--global") {
      Some(rest) if name == "set" && (rest.is_empty() || rest.starts_with(' ')) => {
        (rest.trim(), CvarLineTarget::Global)
      }
      _ => (args, CvarLineTarget::Session),
    };
    if name == "cvar" {
      match args {
        "" => match self.send_cvar_line("", CvarLineTarget::Session).await {
          Ok(reply) => {
            let rows: Vec<String> = reply
              .values
              .iter()
              .map(|CvarValue { id, value }| format!("{id} = {}", value_text(value)))
              .collect();
            self.plain_row(&rows.join("\n"), view);
          }
          Err(failure) => self.error_row(&failure.to_string(), view),
        },
        "save" => {
          let saved = self
            .bounded_request(
              Duration::from_millis(UI_REQUEST_TIMEOUT_MS),
              DaemonCommand::CvarSave {
                id: None,
                active_session_id: self.active_session_id.clone(),
                rest: Map::default(),
              },
            )
            .await;
          match saved {
            Ok(_) => {
              self.plain_row("Saved this session's cvars to its agent cfg", view);
            }
            Err(error) => self.error_row(&format!("{error:#}"), view),
          }
        }
        _ => self.note_as(
          "Usage: /cvar [set|toggle|alias|save]",
          StatusKind::Warning,
          view,
        ),
      }
      return;
    }
    let usage = match name {
      "set" => "Usage: /cvar set [--global] <id> <value>",
      "toggle" => "Usage: /cvar toggle <id>",
      _ => "Usage: /cvar alias <name> \"<commands>\"",
    };
    let parsed = parse_list(&format!("{name} {args}"));
    let Ok([command @ (Command::Set { .. } | Command::Toggle { .. } | Command::Alias { .. })]) =
      parsed.as_deref()
    else {
      self.note_as(usage, StatusKind::Warning, view);
      return;
    };
    let line = render_list(std::slice::from_ref(command));
    self.run_cvar_line(&line, target, view).await;
  }
}
