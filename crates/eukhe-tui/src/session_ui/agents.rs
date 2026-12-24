use eukhe_types::daemon::StreamingBehavior;

use super::{AgentView, ChatEntry, SessionUi, SubmitBehavior};
use crate::agent_delivery::{
  deliver_agent_message, delivery_summary, prepare_agent_delivery, steer_when_streaming,
  AgentDelivery, DeliveryError,
};
use crate::swarm_block::{
  agent_name, family_members, mention_items, resolve_agent, roster_lines, AgentLookup, SwarmRow,
};

#[derive(Debug)]
pub(crate) enum AgentsUpdate {
  Message(AgentMessageOutcome),
  Worker(super::workers::WorkerOutcome),
}

#[derive(Debug)]
pub(crate) struct AgentMessageOutcome {
  pub(crate) active_session_id: String,
  pub(crate) target: String,
  pub(crate) draft: String,
  pub(crate) result: Result<Option<String>, DeliveryError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MentionRoute {
  NotAgent,
  Handled,
}

fn split_mention(text: &str) -> Option<(&str, &str)> {
  let rest = text.strip_prefix('@')?;
  if rest.starts_with('"') {
    return None;
  }
  let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
  let token = &rest[..end];
  (!token.is_empty()).then(|| (token, rest[end..].trim()))
}

fn names_path(cwd: &std::path::Path, token: &str) -> bool {
  let path = match token.strip_prefix("~/") {
    Some(rest) => eukhe_types::platform::home_dir()
      .unwrap_or_default()
      .join(rest),
    None => cwd.join(token),
  };
  path.exists()
}

impl SessionUi {
  fn family_root_name(&self) -> std::borrow::Cow<'_, str> {
    let keys = self.family_identity().keys();
    self
      .roster
      .iter()
      .find(|entry| {
        crate::subagents::summary_identity_keys(&entry["summary"])
          .iter()
          .any(|key| keys.contains(key))
      })
      .and_then(|entry| {
        entry["summary"]
          .get("sessionName")
          .and_then(serde_json::Value::as_str)
          .filter(|name| !name.is_empty())
      })
      .or_else(|| self.session_name.as_deref().filter(|name| !name.is_empty()))
      .map_or_else(
        || std::borrow::Cow::Borrowed(self.active_session_id.as_str()),
        std::borrow::Cow::Borrowed,
      )
  }

  pub(super) fn route_agent_mention(
    &mut self,
    text: &str,
    behavior: SubmitBehavior,
    view: &mut AgentView,
  ) -> MentionRoute {
    let Some((token, message)) = split_mention(text) else {
      return MentionRoute::NotAgent;
    };
    let identity = self.family_identity();
    let root_name = self.family_root_name();
    let members = family_members(&self.roster, &identity);
    let (name, summary) = match resolve_agent(&members, &root_name, token) {
      AgentLookup::Found(entry) => (agent_name(entry), delivery_summary(&entry["summary"])),
      AgentLookup::Ambiguous(paths) => {
        let choices = paths
          .iter()
          .map(|path| format!("@{path}"))
          .collect::<Vec<_>>()
          .join(", ");
        view.editor.set_text(text);
        self.error_row(
          &format!("@{token} names several agents; use one of {choices}"),
          view,
        );
        return MentionRoute::Handled;
      }
      AgentLookup::Unknown if names_path(&self.cwd, token) => {
        return MentionRoute::NotAgent;
      }
      AgentLookup::Unknown => {
        view.editor.set_text(text);
        self.error_row(
          &format!("No agent named @{token} in this session (/agents lists them)"),
          view,
        );
        return MentionRoute::Handled;
      }
    };
    if message.is_empty() {
      view.editor.set_text(text);
      self.error_row(&format!("Usage: @{token} <message>"), view);
      return MentionRoute::Handled;
    }
    if let Some(error) = &self.reconnection_failed {
      let row = format!("Daemon reconnection failed: {error}");
      self.error_row(&row, view);
      view.editor.set_text(text);
      return MentionRoute::Handled;
    }
    let streaming = match behavior {
      SubmitBehavior::FollowUp => Some(StreamingBehavior::FollowUp),
      SubmitBehavior::Steer => steer_when_streaming(&summary),
    };
    let resume_config = self.create_options().create_config();
    let fallback_cwd = self.cwd.clone();
    view.push_entry(ChatEntry::Swarm(Box::new(SwarmRow::Sent {
      to: name.clone(),
      text: message.to_string(),
    })));
    self.last_status_index = None;
    self.dirty = true;
    let client = self.client.clone();
    let notes = self.agents_updates.clone();
    let active_session_id = self.active_session_id.clone();
    let delivery = AgentDelivery {
      summary,
      text: message.to_string(),
      behavior: streaming,
      resume_config,
      reply_to: Some(active_session_id.clone()),
    };
    let draft = text.to_string();
    tokio::spawn(async move {
      let result = match prepare_agent_delivery(delivery, fallback_cwd).await {
        Ok(prepared) => deliver_agent_message(&client, prepared.delivery, || {})
          .await
          .map(|resumed| resumed.and(prepared.cwd_notice)),
        Err(error) => Err(error),
      };
      let _ = notes.send(AgentsUpdate::Message(AgentMessageOutcome {
        active_session_id,
        target: name,
        draft,
        result,
      }));
    });
    MentionRoute::Handled
  }

  pub(crate) fn apply_agents_update(&mut self, update: AgentsUpdate, view: &mut AgentView) {
    match update {
      AgentsUpdate::Message(outcome) => self.apply_agent_message_outcome(outcome, view),
      AgentsUpdate::Worker(outcome) => self.apply_worker_outcome(outcome, view),
    }
  }

  fn apply_agent_message_outcome(&mut self, outcome: AgentMessageOutcome, view: &mut AgentView) {
    if outcome.active_session_id != self.active_session_id {
      return;
    }
    match outcome.result {
      Ok(None) => {}
      Ok(Some(notice)) => self.note(&notice, view),
      Err(error) => {
        self.error_row(
          &format!("Message to {} failed: {error}", outcome.target),
          view,
        );
        if view.editor.get_text().is_empty() {
          view.editor.set_text(&outcome.draft);
        }
      }
    }
    self.dirty = true;
  }

  pub(super) fn handle_agents_command(&mut self, args: &str, text: &str, view: &mut AgentView) {
    if !args.trim().is_empty() {
      view.editor.set_text(text);
      self.error_row("Usage: /agents", view);
      return;
    }
    let members = family_members(&self.roster, &self.family_identity());
    if members.is_empty() {
      self.note("This session has no agents.", view);
      return;
    }
    view.push_entry(ChatEntry::Swarm(Box::new(SwarmRow::Roster(roster_lines(
      &members,
    )))));
    self.last_status_index = None;
    self.dirty = true;
  }

  pub(super) fn refresh_agent_mentions(&self, view: &mut AgentView) {
    let members = family_members(&self.roster, &self.family_identity());
    let items = mention_items(&members, &self.family_root_name());
    view.editor.set_autocomplete_agent_mentions(items);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_an_unquoted_leading_token_is_a_mention() {
    assert_eq!(
      [
        split_mention("@worker-1 check the tests"),
        split_mention("@worker-1"),
        split_mention("@\"my file.txt\" explain"),
        split_mention("ask @worker-1"),
        split_mention("@ hello"),
      ],
      [
        Some(("worker-1", "check the tests")),
        Some(("worker-1", "")),
        None,
        None,
        None,
      ]
    );
  }
}
