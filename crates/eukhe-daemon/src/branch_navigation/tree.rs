use crate::types::text_blocks;
use std::collections::HashMap;
use std::sync::Arc;

use eukhe_ai::utils::text::MessageContent;
use eukhe_chord::context::Context;
use eukhe_core::durable::{hidden_input, BranchSummaryData, BRANCH_SUMMARY_ENTRY, CUSTOM_ENTRY};
use eukhe_durable::entries::{COMPACTION_ENTRY, USER_ENTRY};
use eukhe_durable::harness::Harness;
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{
  ConversationId, ConversationParent, ConversationQuery, ConversationRecord, Cursor, EntryId,
  EntryQuery, EntryRecord, Storage,
};
use eukhe_types::pi_ai::Message;
use serde_json::{json, Value};

use crate::worker::durable_host::wire_messages::{
  assistant_context_tokens, entry_wire_message_with,
};

const PAGE_SIZE: usize = 256;

#[derive(Debug, Clone)]
pub(crate) struct TreeEntry {
  pub(crate) record: EntryRecord,
  pub(crate) parent: Option<EntryId>,
  tokens_before: u64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ConversationTip {
  pub(crate) id: ConversationId,
  pub(crate) tip: Option<EntryId>,
}

#[derive(Debug, Default)]
pub(crate) struct SessionTree {
  entries: Vec<TreeEntry>,
  by_id: HashMap<EntryId, usize>,
  conversations: Vec<ConversationTip>,
  leaf: Option<EntryId>,
}

struct Lineage {
  parent: Option<ConversationParent>,
  own: Vec<(EntryId, Option<EntryId>, u64)>,
}

fn through(
  lineages: &HashMap<ConversationId, Lineage>,
  conversation: ConversationId,
  at: EntryId,
) -> (Option<EntryId>, u64) {
  let mut current = conversation;
  while let Some(lineage) = lineages.get(&current) {
    let index = lineage.own.partition_point(|(id, _, _)| *id <= at);
    if let Some(index) = index.checked_sub(1) {
      return (lineage.own[index].1, lineage.own[index].2);
    }
    if let Some(parent) = lineage.parent {
      current = parent.conversation_id;
    } else {
      break;
    }
  }
  (None, 0)
}

impl SessionTree {
  /// # Errors
  pub(crate) async fn load(
    harness: &Harness,
    main: ConversationId,
    cx: &Context,
  ) -> SessionResult<Self> {
    let storage = Arc::clone(harness.storage());
    let cx = cx.clone();
    harness
      .read_on_line(async move { Self::scan(storage.as_ref(), main, &cx).await })
      .await
  }

  async fn scan(storage: &dyn Storage, main: ConversationId, cx: &Context) -> SessionResult<Self> {
    let conversations = user_conversations(storage, cx).await?;
    let mut lineages: HashMap<ConversationId, Lineage> = HashMap::new();
    let mut tree = Self::default();
    for conversation in conversations {
      let (base, base_tokens) = conversation.parent.map_or((None, 0), |parent| {
        through(&lineages, parent.conversation_id, parent.at)
      });
      let mut lineage = Lineage {
        parent: conversation.parent,
        own: Vec::new(),
      };
      let (mut leaf, mut tokens) = (base, base_tokens);
      for record in own_entries(storage, &conversation, cx).await? {
        let id = record.id;
        if entry_wire_message_with(&record, tokens).is_some() {
          let next_tokens = assistant_context_tokens(&record).unwrap_or(tokens);
          tree.entries.push(TreeEntry {
            record,
            parent: leaf,
            tokens_before: tokens,
          });
          leaf = Some(id);
          tokens = next_tokens;
        }
        lineage.own.push((id, leaf, tokens));
      }
      let tip = lineage
        .own
        .last()
        .map(|(id, _, _)| *id)
        .or_else(|| conversation.parent.map(|parent| parent.at));
      tree.conversations.push(ConversationTip {
        id: conversation.id,
        tip,
      });
      if conversation.id == main {
        tree.leaf = leaf;
      }
      lineages.insert(conversation.id, lineage);
    }
    tree.entries.sort_by_key(|entry| entry.record.id);
    tree.by_id = tree
      .entries
      .iter()
      .enumerate()
      .map(|(index, entry)| (entry.record.id, index))
      .collect();
    Ok(tree)
  }

  pub(crate) fn leaf(&self) -> Option<EntryId> {
    self.leaf
  }

  pub(crate) fn entry(&self, id: EntryId) -> Option<&TreeEntry> {
    self.by_id.get(&id).map(|index| &self.entries[*index])
  }

  pub(crate) fn conversations(&self) -> &[ConversationTip] {
    &self.conversations
  }

  pub(crate) fn flat_nodes(&self, labels: impl Fn(&str) -> Option<(String, String)>) -> Vec<Value> {
    self
      .entries
      .iter()
      .filter_map(|entry| {
        let id = entry.record.id.to_string();
        let mut node = json!({ "entry": entry_json(entry)? });
        if let Some((label, timestamp)) = labels(&id) {
          node["label"] = json!(label);
          node["labelTimestamp"] = json!(timestamp);
        }
        Some(node)
      })
      .collect()
  }

  pub(crate) fn entry_json(&self, id: EntryId) -> Option<Value> {
    self.entry(id).and_then(entry_json)
  }

  pub(crate) fn file_entries(&self) -> Vec<eukhe_types::session::FileEntry> {
    self
      .entries
      .iter()
      .filter_map(entry_json)
      .filter_map(|entry| serde_json::from_value(entry).ok())
      .collect()
  }

  pub(crate) fn user_messages_for_forking(&self) -> Vec<Value> {
    self
      .entries
      .iter()
      .filter_map(|entry| {
        let text = user_entry_text(&entry.record)?;
        Some(json!({ "entryId": entry.record.id.to_string(), "text": text }))
      })
      .collect()
  }
}

pub(crate) fn user_entry_text(record: &EntryRecord) -> Option<String> {
  if record.kind != USER_ENTRY.kind() || hidden_input(record).is_some() {
    return None;
  }
  let Some(Message::User(message)) = record.model.as_deref().and_then(<[Message]>::first) else {
    return None;
  };
  let text = message.content.content_text("").into_owned();
  (!text.is_empty()).then_some(text)
}

pub(crate) fn is_custom_entry(record: &EntryRecord) -> bool {
  record.kind == CUSTOM_ENTRY.kind() || hidden_input(record).is_some()
}

pub(crate) fn custom_entry_text(record: &EntryRecord) -> Option<String> {
  let message = entry_wire_message_with(record, 0)?;
  match message.get("content") {
    Some(Value::String(text)) => Some(text.clone()),
    Some(Value::Array(blocks)) => {
      let text = text_blocks(blocks).collect::<String>();
      (!text.is_empty()).then_some(text)
    }
    _ => None,
  }
}

fn entry_json(entry: &TreeEntry) -> Option<Value> {
  let record = &entry.record;
  let message = entry_wire_message_with(record, entry.tokens_before)?;
  let timestamp = message
    .get("timestamp")
    .and_then(Value::as_u64)
    .unwrap_or(0);
  let kind = record.kind.as_str();
  let header = |entry_type: &str| {
    json!({
        "type": entry_type,
        "id": record.id.to_string(),
        "parentId": entry.parent.map(|parent| parent.to_string()),
        "timestamp": crate::util::iso_from_unix_ms(timestamp),
    })
  };
  let object = if kind == COMPACTION_ENTRY.kind() {
    let mut object = header("compaction");
    object["summary"] = message["summary"].clone();
    object["firstKeptEntryId"] = Value::String(record.head.unwrap_or(record.id).to_string());
    object["tokensBefore"] = json!(entry.tokens_before);
    object
  } else if is_custom_entry(record) {
    let mut object = header("custom_message");
    for key in ["customType", "content", "details", "display"] {
      if let Some(value) = message.get(key) {
        object[key] = value.clone();
      }
    }
    object
  } else if kind == BRANCH_SUMMARY_ENTRY.kind() {
    let mut object = header("branch_summary");
    let data: BranchSummaryData =
      serde_json::from_value(Value::from(record.data.as_ref()?)).ok()?;
    object["fromId"] = Value::String(data.from_id);
    object["summary"] = Value::String(data.summary);
    if let Some(details) = data.details {
      object["details"] = details;
    }
    if let Some(from_hook) = data.from_hook {
      object["fromHook"] = json!(from_hook);
    }
    object
  } else {
    let mut object = header("message");
    object["message"] = message;
    object
  };
  Some(object)
}

async fn user_conversations(
  storage: &dyn Storage,
  cx: &Context,
) -> SessionResult<Vec<ConversationRecord>> {
  let query = ConversationQuery::default();
  let mut conversations = Vec::new();
  let mut cursor: Option<Cursor> = None;
  loop {
    let page = storage
      .scan_conversations(&query, PAGE_SIZE, cursor.as_ref(), cx)
      .await?;
    conversations.extend(
      page
        .items
        .into_iter()
        .filter(|record| record.owner.is_none()),
    );
    if let Some(next) = page.next {
      cursor = Some(next);
    } else {
      break;
    }
  }
  Ok(conversations)
}

async fn own_entries(
  storage: &dyn Storage,
  conversation: &ConversationRecord,
  cx: &Context,
) -> SessionResult<Vec<EntryRecord>> {
  let query = EntryQuery {
    conversation_id: conversation.id,
    min_entry_id: conversation
      .parent
      .map(|parent| EntryId::from_number(parent.at.get() + 1)),
    max_entry_id: None,
    order: None,
  };
  let mut entries = Vec::new();
  let mut cursor: Option<Cursor> = None;
  loop {
    let page = storage
      .scan_entries(&query, PAGE_SIZE, cursor.as_ref(), cx)
      .await?;
    entries.extend(
      page
        .items
        .into_iter()
        .filter(|entry| entry.conversation_id == conversation.id),
    );
    if let Some(next) = page.next {
      cursor = Some(next);
    } else {
      break;
    }
  }
  entries.reverse();
  Ok(entries)
}
