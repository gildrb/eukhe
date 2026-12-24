use eukhe_types::session::{AgentMessage, FileEntry, GitContext, GitStateEntry};

use super::manager::SessionManager;

impl SessionManager {
  #[must_use]
  pub fn has_user_content(&self) -> bool {
    let mut content = self
      .get_all_entries()
      .iter()
      .filter(|entry| is_content(entry))
      .peekable();
    content.next_if(|entry| matches!(entry, FileEntry::ModelChange { .. }));
    content.next_if(|entry| matches!(entry, FileEntry::ThinkingLevelChange { .. }));
    content.next_if(|entry| matches!(entry, FileEntry::ServiceTierChange { .. }));
    content.next().is_some()
  }

  pub fn append_git_state(&mut self, git: GitContext) -> String {
    let base = self.next_base();
    self.append_entry(FileEntry::GitState {
      payload: GitStateEntry { git },
      base,
    })
  }

  pub fn record_git_state_if_changed(&mut self, git: GitContext) -> Option<String> {
    if self.active_git_context().as_ref() == Some(&git) {
      return None;
    }
    Some(self.append_git_state(git))
  }

  fn active_git_context(&self) -> Option<GitContext> {
    self
      .latest_git_context()
      .or_else(|| self.get_header().and_then(|header| header.git.clone()))
  }

  #[must_use]
  pub fn get_user_messages_for_forking(&self) -> Vec<(String, String)> {
    self
      .get_all_entries()
      .iter()
      .filter_map(|entry| match entry {
        FileEntry::Message {
          message: AgentMessage::User(user),
          ..
        } => {
          let text = user.content.text();
          let id = entry.id().map(str::to_string)?;
          (!text.is_empty()).then_some((id, text))
        }
        _ => None,
      })
      .collect()
  }

  #[must_use]
  pub fn get_branch(&self, from_id: Option<&str>) -> Vec<&FileEntry> {
    let start = from_id.or_else(|| self.get_leaf_id());
    let mut path = Vec::new();
    let mut current = start;
    while let Some(id) = current {
      let Some(entry) = self.get_entry_by_id(id) else {
        break;
      };
      path.push(entry);
      current = entry.parent_id();
    }
    path.reverse();
    path
  }

  /// # Panics
  pub fn branch(&mut self, branch_from_id: &str) {
    self.assert_entry_exists(branch_from_id);
    self.set_leaf_id(Some(branch_from_id));
  }

  /// # Panics
  fn assert_entry_exists(&self, id: &str) {
    assert!(self.get_entry_by_id(id).is_some(), "Entry {id} not found");
  }

  /// # Panics
  pub fn branch_with_summary(
    &mut self,
    branch_from_id: Option<&str>,
    summary: &str,
    details: Option<serde_json::Value>,
    from_hook: Option<bool>,
    usage: Option<eukhe_types::ai::Usage>,
  ) -> String {
    if let Some(branch_from_id) = branch_from_id {
      self.assert_entry_exists(branch_from_id);
    }
    self.set_leaf_id(branch_from_id);
    let base = self.next_base();
    self.append_entry(FileEntry::BranchSummary {
      payload: eukhe_types::session::BranchSummaryEntry {
        from_id: branch_from_id.map_or_else(|| "root".to_string(), str::to_string),
        summary: summary.to_string(),
        details,
        from_hook,
        usage,
      },
      base,
    })
  }
}

fn is_content(entry: &FileEntry) -> bool {
  match entry {
    FileEntry::Message { .. }
    | FileEntry::CustomMessage { .. }
    | FileEntry::Custom { .. }
    | FileEntry::ModelChange { .. }
    | FileEntry::ThinkingLevelChange { .. }
    | FileEntry::ServiceTierChange { .. }
    | FileEntry::SessionInfo { .. }
    | FileEntry::Label { .. }
    | FileEntry::Compaction { .. }
    | FileEntry::BranchSummary { .. } => true,
    FileEntry::Header { .. }
    | FileEntry::ChildUsageAttributed { .. }
    | FileEntry::SessionState { .. }
    | FileEntry::GitState { .. }
    | FileEntry::Unknown { .. } => false,
  }
}

#[cfg(test)]
mod tests {
  use crate::session::manager::SessionManager;
  use eukhe_types::pi_ai::Api;
  use eukhe_types::session::AgentMessage;

  fn assistant() -> AgentMessage {
    AgentMessage::Assistant(eukhe_types::ai::AssistantMessage {
      content: vec![],
      api: Api::parse("openai-completions"),
      provider: "openai".to_string(),
      model: "m".into(),
      response_model: None,
      response_id: None,
      diagnostics: None,
      usage: eukhe_types::ai::Usage::default(),
      stop_reason: eukhe_types::ai::StopReason::Stop,
      stop_reason_raw: None,
      error_message: None,
      timestamp: 0,
      timing: None,
      rest: serde_json::Map::default(),
    })
  }

  fn user(text: &str) -> AgentMessage {
    AgentMessage::User(eukhe_types::ai::UserMessage {
      content: eukhe_types::ai::UserContent::Text(text.to_string()),
      timestamp: 0,
      rest: serde_json::Map::default(),
    })
  }

  #[test]
  fn branch_and_summary() {
    let tmp = tempfile::tempdir().unwrap();
    let mut manager = SessionManager::in_memory(tmp.path());
    let a = manager.append_message(user("first"));
    let b = manager.append_message(assistant());
    assert_eq!(manager.get_branch(None).len(), 2);
    manager.branch(&a);
    assert_eq!(manager.get_branch(None).len(), 1);
    let summary_id = manager.branch_with_summary(Some(&a), "went back", None, None, None);
    assert!(manager.get_entry_by_id(&summary_id).is_some());
    assert!(manager.get_entry_by_id(&b).is_some());
  }

  #[test]
  fn user_content_detection() {
    let tmp = tempfile::tempdir().unwrap();
    let mut manager = SessionManager::in_memory(tmp.path());
    manager.append_model_change("openai", "m");
    manager.append_thinking_level_change("medium");
    assert!(!manager.has_user_content());
    manager.append_message(user("real content"));
    assert!(manager.has_user_content());
  }

  #[test]
  fn labels_on_active_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let mut manager = SessionManager::in_memory(tmp.path());
    let a = manager.append_message(user("first"));
    let label_entry = manager.append_label_change(&a, Some("checkpoint"));
    assert!(manager.get_entry_by_id(&label_entry).is_some());
    assert_eq!(manager.get_label(&a).as_deref(), Some("checkpoint"));
    manager.append_label_change(&a, None);
    assert_eq!(manager.get_label(&a), None);
  }
}
