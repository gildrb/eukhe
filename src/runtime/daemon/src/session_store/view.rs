use crate::types::{message_role, MessageRole};

use super::{json, EntryType, MessageWindowScalars, SessionEntry, SessionFile, Value};

pub(crate) fn is_warning_shown_row(entry: &SessionEntry) -> bool {
  entry.type_ == EntryType::Custom
    && entry.fields.get("customType").and_then(Value::as_str)
      == Some(eukhe_core::storage::history::ANTHROPIC_WARNING_SHOWN_CUSTOM_TYPE)
    && entry
      .fields
      .get("data")
      .and_then(|data| data.get("shown"))
      .and_then(Value::as_bool)
      .unwrap_or(false)
}

impl SessionFile {
  #[must_use]
  pub fn anthropic_warning_shown(&self) -> bool {
    self.anthropic_warning_shown
  }

  #[must_use]
  pub fn entries(&self) -> &[SessionEntry] {
    &self.entries
  }

  #[must_use]
  pub fn entry(&self, id: &str) -> Option<&SessionEntry> {
    self.by_id.get(id).map(|&index| &self.entries[index])
  }

  #[must_use]
  pub fn leaf_id(&self) -> Option<&str> {
    self.leaf_id.as_deref()
  }

  #[must_use]
  pub fn session_id(&self) -> &str {
    &self.header.id
  }

  #[must_use]
  pub fn rlm_depth(&self) -> Option<u32> {
    self
      .header
      .rlm_depth
      .and_then(|depth| u32::try_from(depth).ok())
  }

  #[must_use]
  pub fn branch(&self) -> Vec<&SessionEntry> {
    let mut path = self.active_rows().collect::<Vec<_>>();
    path.reverse();
    path
  }

  pub(super) fn active_rows(&self) -> impl Iterator<Item = &SessionEntry> {
    self
      .ancestor_positions(|_| None)
      .take_while(|&position| {
        self.window.as_ref().is_none_or(|window| {
          position >= window.loaded_entries
            || window.retained_ids.contains(&self.entries[position].id)
        })
      })
      .map(|position| &self.entries[position])
  }

  #[must_use]
  pub fn branch_bridged(&self) -> Vec<&SessionEntry> {
    self.bridged(|position| &self.entries[position])
  }

  fn bridged<T>(&self, project: impl Fn(usize) -> T) -> Vec<T> {
    let mut branch = self
      .ancestor_positions(|position| position.checked_sub(1))
      .map(project)
      .collect::<Vec<_>>();
    branch.reverse();
    branch
  }

  pub(crate) fn branch_bridged_positions(&self) -> Vec<usize> {
    self.bridged(std::convert::identity)
  }

  fn ancestor_positions<'a>(
    &'a self,
    missing_parent: impl Fn(usize) -> Option<usize> + 'a,
  ) -> impl Iterator<Item = usize> + 'a {
    let mut seen = std::collections::HashMap::new();
    let leaf = self.leaf_id().and_then(|id| self.by_id.get(id).copied());
    let end = leaf.map_or(0, |position| position + 1);
    let mut contiguous = end..end;
    std::iter::successors(leaf, move |&position| {
      let parent = self.entries[position].parent_id.as_ref()?;
      self
        .by_id
        .get(parent)
        .copied()
        .or_else(|| missing_parent(position))
    })
    .take_while(move |&position| {
      if seen.is_empty() && position + 1 == contiguous.start {
        contiguous.start = position;
        return true;
      }
      if contiguous.contains(&position) {
        return false;
      }
      let word = seen.entry(position / 64).or_insert(0_u64);
      let bit = 1_u64 << (position % 64);
      let fresh = *word & bit == 0;
      *word |= bit;
      fresh
    })
  }

  pub(crate) fn window_boundary_model(&self) -> Option<&(String, String)> {
    self.window.as_ref()?.boundary_model.as_ref()
  }
  pub fn session_name(&self) -> Option<&str> {
    self
      .entries()
      .iter()
      .rev()
      .find(|entry| entry.type_ == EntryType::SessionInfo)
      .and_then(|entry| entry.fields.get("name"))
      .and_then(Value::as_str)
      .map(str::trim)
      .filter(|name| !name.is_empty())
  }

  pub fn state(&self) -> Option<String> {
    self
      .entries()
      .iter()
      .rev()
      .find(|entry| entry.type_ == EntryType::SessionState)
      .and_then(|entry| entry.fields.get("state"))
      .and_then(|state| state.get("status"))
      .and_then(Value::as_str)
      .map(normalize_state_status)
  }

  #[must_use]
  pub fn messages(&self) -> Vec<Value> {
    let mut messages = Vec::new();
    self.walk_message_values(|message| messages.push(message.into_owned()));
    messages
  }

  #[must_use]
  pub fn scan_message_scalars(&self) -> MessageWindowScalars {
    let mut scalars = MessageWindowScalars::default();
    self.walk_message_values(|message| {
      scalars.message_count += 1;
      if let Some(timestamp) = crate::types::message_timestamp_ms(&message) {
        scalars.last_timestamp_ms = Some(timestamp);
      }
    });
    scalars
  }

  fn walk_message_values<'a>(&'a self, mut visit: impl FnMut(std::borrow::Cow<'a, Value>)) {
    let branch = self.branch();
    let mut visible = branch.as_slice();
    if let Some(position) = branch
      .iter()
      .rposition(|entry| entry.type_ == EntryType::Compaction)
    {
      let compaction = branch[position];
      let first_kept = compaction
        .fields
        .get("firstKeptEntryId")
        .and_then(Value::as_str)
        .unwrap_or_default();
      let start = branch[..position]
        .iter()
        .position(|entry| entry.id == first_kept && branch_message(entry).is_some())
        .unwrap_or(position);
      let retained_count = branch[start..position]
        .iter()
        .filter_map(|entry| branch_message(entry))
        .count();
      visit(std::borrow::Cow::Owned(compaction_summary_message(
        compaction,
        retained_count,
      )));
      visible = &branch[start..];
    }
    for message in visible.iter().filter_map(|entry| branch_message(entry)) {
      visit(message.wire_value());
    }
  }

  #[must_use]
  pub fn message_count(&self) -> usize {
    let (loaded, count) = self.window.as_ref().map_or((0, 0), |window| {
      (window.loaded_entries, window.message_count)
    });
    count
      + self.entries[loaded..]
        .iter()
        .filter(|entry| entry.type_ == EntryType::Message)
        .count()
  }

  pub fn first_message(&self) -> Option<String> {
    if let Some(window) = &self.window {
      return window.first_message.clone();
    }
    self
      .entries
      .iter()
      .filter(|e| e.type_ == EntryType::Message)
      .filter_map(|e| e.fields.get("message"))
      .find(|m| message_role(m) == Some(MessageRole::User))
      .map(message_text)
      .filter(|t| !t.is_empty())
  }

  #[must_use]
  pub fn has_user_content(&self) -> bool {
    let mut content = self
      .entries
      .iter()
      .map(|entry| &entry.type_)
      .filter(|type_| type_.is_content())
      .peekable();
    for prefix in [
      EntryType::ModelChange,
      EntryType::ThinkingLevelChange,
      EntryType::ServiceTierChange,
    ] {
      content.next_if(|type_| **type_ == prefix);
    }
    content.next().is_some()
  }
}

enum BranchMessage<'a> {
  Stored(&'a Value),
  Custom(&'a SessionEntry),
}

impl<'a> BranchMessage<'a> {
  fn wire_value(self) -> std::borrow::Cow<'a, Value> {
    match self {
      Self::Stored(message) => std::borrow::Cow::Borrowed(message),
      Self::Custom(entry) => {
        let mut message = entry.fields.clone();
        if let Some(object) = message.as_object_mut() {
          object.insert("role".to_string(), Value::String("custom".to_string()));
          object.insert(
            "timestamp".to_string(),
            Value::String(entry.timestamp.clone()),
          );
        }
        std::borrow::Cow::Owned(message)
      }
    }
  }
}

fn branch_message(entry: &SessionEntry) -> Option<BranchMessage<'_>> {
  match &entry.type_ {
    EntryType::Message => entry.fields.get("message").map(BranchMessage::Stored),
    EntryType::CustomMessage => Some(BranchMessage::Custom(entry)),
    EntryType::Session
    | EntryType::Custom
    | EntryType::ModelChange
    | EntryType::ThinkingLevelChange
    | EntryType::ServiceTierChange
    | EntryType::SessionInfo
    | EntryType::SessionState
    | EntryType::Label
    | EntryType::Compaction
    | EntryType::BranchSummary
    | EntryType::ChildUsageAttributed
    | EntryType::Other(_) => None,
  }
}

fn compaction_summary_message(entry: &SessionEntry, retained_count: usize) -> Value {
  let timestamp = crate::util::iso_to_unix_ms(&entry.timestamp).unwrap_or(0);
  let mut message = json!({
      "role": "compactionSummary",
      "summary": entry.fields.get("summary").cloned().unwrap_or_default(),
      "tokensBefore": entry.fields.get("tokensBefore").cloned().unwrap_or_else(|| json!(0)),
      "retainedMessageCount": retained_count as u64,
  });
  if let Some(custom_instructions) = entry.fields.get("customInstructions") {
    message["customInstructions"] = custom_instructions.clone();
  }
  message["timestamp"] = json!(timestamp);
  message
}

pub(super) fn message_text(message: &Value) -> String {
  crate::types::message_text(message)
}

pub(super) fn normalize_state_status(status: &str) -> String {
  match status {
    "hidden" | "sleep" => "archived".to_string(),
    other => other.to_string(),
  }
}
