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
  matches!(
    entry,
    FileEntry::Message { .. }
      | FileEntry::CustomMessage { .. }
      | FileEntry::Custom { .. }
      | FileEntry::ModelChange { .. }
      | FileEntry::ThinkingLevelChange { .. }
      | FileEntry::ServiceTierChange { .. }
      | FileEntry::SessionInfo { .. }
      | FileEntry::Label { .. }
      | FileEntry::Compaction { .. }
      | FileEntry::BranchSummary { .. }
  )
}

#[cfg(test)]
#[path = "manager_ext_tests.rs"]
mod tests;
