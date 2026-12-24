use super::{
  format_iso_now, generate_id, AgentMessage, ChildUsageOrigin, EntryBase, FileEntry,
  SessionManager, SessionState, SessionStateStatus,
};

impl SessionManager {
  pub(crate) fn append_entry(&mut self, entry: FileEntry) -> String {
    if let Some(window) = &mut self.window {
      window.record_append(&entry);
    }
    let id = entry.id().map_or_default(str::to_string);
    self.file_entries.push(entry);
    self.by_id.insert(id.clone(), self.file_entries.len() - 1);
    self.leaf_id = Some(id.clone());
    id
  }

  pub(crate) fn next_base(&self) -> EntryBase {
    EntryBase {
      id: Some(if self.window.is_some() {
        uuid::Uuid::new_v4().to_string()
      } else {
        generate_id(|id| self.by_id.contains_key(id))
      }),
      parent_id: self.leaf_id.clone(),
      timestamp: Some(format_iso_now()),
      rest: eukhe_types::JsonMap::new(),
    }
  }

  pub fn append_message(&mut self, message: AgentMessage) -> String {
    let base = self.next_base();
    self.append_entry(FileEntry::Message { message, base })
  }

  pub fn append_thinking_level_change(&mut self, thinking_level: &str) -> String {
    let base = self.next_base();
    self.append_entry(FileEntry::ThinkingLevelChange {
      payload: eukhe_types::session::ThinkingLevelChangeEntry {
        thinking_level: thinking_level.to_string(),
      },
      base,
    })
  }

  pub fn append_model_change(&mut self, provider: &str, model_id: &str) -> String {
    let base = self.next_base();
    self.append_entry(FileEntry::ModelChange {
      payload: eukhe_types::session::ModelChangeEntry {
        provider: provider.to_string(),
        model_id: model_id.to_string(),
      },
      base,
    })
  }

  pub fn append_compaction(&mut self, payload: eukhe_types::session::CompactionEntry) -> String {
    let base = self.next_base();
    self.append_entry(FileEntry::Compaction { payload, base })
  }

  pub fn append_custom_entry(
    &mut self,
    custom_type: &str,
    data: Option<serde_json::Value>,
  ) -> String {
    let base = self.next_base();
    self.append_entry(FileEntry::Custom {
      payload: eukhe_types::session::CustomEntry {
        custom_type: custom_type.to_string(),
        data,
        rest: serde_json::Map::default(),
      },
      base,
    })
  }

  pub fn append_custom_message(
    &mut self,
    custom_type: &str,
    content: eukhe_types::ai::UserContent,
    display: bool,
    details: Option<serde_json::Value>,
  ) -> String {
    let base = self.next_base();
    self.append_entry(FileEntry::CustomMessage {
      payload: eukhe_types::session::CustomMessageEntry {
        custom_type: custom_type.to_string(),
        content,
        details,
        display,
        rest: serde_json::Map::default(),
      },
      base,
    })
  }

  /// # Errors
  pub fn append_child_usage_attribution(
    &mut self,
    target_id: &str,
    child_usage: eukhe_types::ai::Usage,
    aggregate_usage: eukhe_types::ai::Usage,
    origin: Option<ChildUsageOrigin>,
  ) -> std::io::Result<String> {
    let target = self
      .by_id
      .get(target_id)
      .copied()
      .and_then(|index| self.file_entries.get_mut(index));
    let Some(FileEntry::Message {
      message: AgentMessage::Assistant(assistant),
      ..
    }) = target
    else {
      return Err(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        format!("Assistant message entry {target_id} not found"),
      ));
    };
    assistant.usage = aggregate_usage;
    let base = self.next_base();
    let id = self.append_entry(FileEntry::ChildUsageAttributed {
      payload: eukhe_types::session::ChildUsageAttributionEntry {
        target_id: target_id.to_string(),
        child_usage,
        aggregate_usage,
        origin,
      },
      base,
    });
    Ok(id)
  }

  pub fn append_session_info(&mut self, name: &str) -> String {
    let base = self.next_base();
    self.append_entry(FileEntry::SessionInfo {
      payload: eukhe_types::session::SessionInfoEntry {
        name: Some(name.trim().to_string()),
      },
      base,
    })
  }

  /// # Panics
  pub(crate) fn set_leaf_id(&mut self, leaf_id: Option<&str>) {
    self.assert_full_history();
    self.leaf_id = leaf_id.map(str::to_string);
  }
  pub fn append_session_state(&mut self, status: SessionStateStatus) -> String {
    let base = self.next_base();
    self.append_entry(FileEntry::SessionState {
      payload: eukhe_types::session::SessionStateEntry {
        state: SessionState { status },
      },
      base,
    })
  }
}
