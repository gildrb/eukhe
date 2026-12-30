use eukhe_chord::delta::{Draft, DraftItem, Op, TrackerError};
use eukhe_chord::json::{from_json, to_json, JsonObject, JsonValue};
use eukhe_types::input_origin::{InputOrigin, Report};
use eukhe_types::pi_ai::{Message, UserContent, UserMessage};
use futures::future::BoxFuture;
use futures::FutureExt;
use serde::ser::SerializeStruct;
use serde::{Deserialize, Serialize};

use crate::documents::{ConversationDoc, DocDefinition};
use crate::entries::{UserData, USER_ENTRY};
use crate::harness::types::{
  InputEntry, InputSubmissionDraft, QueueMode, SubmissionDraft, WhenBusy, WriteSubmissionDraft,
};
use crate::session::{SessionResult, Tx};
use crate::types::{
  CheckpointInfo, ConversationId, EntryDraft, EntryHead, EntryId, LatestFork, SubmissionId,
  SubmissionSettlement, TypedEntryDraft,
};

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "mode")]
pub enum InboxItem {
  #[serde(rename = "steer")]
  Steer {
    id: SubmissionId,
    content: UserContent,
    #[serde(default)]
    entry: Option<InputEntry>,
    #[serde(default = "user_origin")]
    origin: InputOrigin,
  },
  #[serde(rename = "followUp")]
  FollowUp {
    id: SubmissionId,
    content: UserContent,
    #[serde(default)]
    entry: Option<InputEntry>,
    #[serde(default = "user_origin")]
    origin: InputOrigin,
  },
  #[serde(rename = "write")]
  Write { id: SubmissionId, entry: JsonValue },
}

impl InboxItem {
  /// # Errors
  pub(crate) fn queued(id: SubmissionId, draft: SubmissionDraft) -> SessionResult<Self> {
    Ok(match draft {
      SubmissionDraft::Write(WriteSubmissionDraft { entry, .. }) => Self::Write {
        id,
        entry: to_json(&entry)?,
      },
      SubmissionDraft::Input(InputSubmissionDraft {
        content,
        when_busy,
        origin,
        entry,
        ..
      }) => match when_busy {
        Some(WhenBusy::Steer) => Self::Steer {
          id,
          content,
          entry,
          origin,
        },
        Some(WhenBusy::FollowUp | WhenBusy::Reject) | None => Self::FollowUp {
          id,
          content,
          entry,
          origin,
        },
      },
    })
  }

  #[must_use]
  pub fn id(&self) -> SubmissionId {
    {
      let (Self::Steer { id, .. } | Self::FollowUp { id, .. } | Self::Write { id, .. }) = self;
      *id
    }
  }
}

fn user_origin() -> InputOrigin {
  InputOrigin::User
}

impl Serialize for InboxItem {
  fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    match self {
      Self::Steer {
        id,
        content,
        entry,
        origin,
      }
      | Self::FollowUp {
        id,
        content,
        entry,
        origin,
      } => {
        let mut item = serializer.serialize_struct("InboxItem", 5)?;
        item.serialize_field("id", id)?;
        let mode = if matches!(self, Self::Steer { .. }) {
          "steer"
        } else {
          "followUp"
        };
        item.serialize_field("mode", mode)?;
        item.serialize_field("content", content)?;
        if let Some(entry) = entry {
          item.serialize_field("entry", entry)?;
        } else {
          item.skip_field("entry")?;
        }
        if *origin == InputOrigin::User {
          item.skip_field("origin")?;
        } else {
          item.serialize_field("origin", origin)?;
        }
        item.end()
      }
      Self::Write { id, entry } => {
        let mut item = serializer.serialize_struct("InboxItem", 3)?;
        item.serialize_field("id", id)?;
        item.serialize_field("mode", "write")?;
        item.serialize_field("entry", entry)?;
        item.end()
      }
    }
  }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InboxState {
  pub items: Vec<InboxItem>,
}

impl InboxState {
  #[must_use]
  pub fn post_tools_input(&self) -> Option<&InboxItem> {
    let mut follow_up = None;
    let mut reset = false;
    for item in &self.items {
      match item {
        InboxItem::Steer { .. } => return Some(item),
        InboxItem::FollowUp { .. } => {
          follow_up.get_or_insert(item);
        }
        InboxItem::Write { entry, .. } => reset |= resets_head(entry),
      }
    }
    follow_up.filter(|_| BoundaryAt::PostTools.takes_follow_ups(reset))
  }

  pub fn steer_report(
    tx: Tx,
    conversation_id: ConversationId,
    id: SubmissionId,
    eligible: fn(&Report) -> bool,
  ) -> BoxFuture<'static, SessionResult<Option<SubmissionId>>> {
    async move {
      let items = tx.doc(&INBOX_DOC, conversation_id).await?.child("items")?;
      let queued = items.value()?;
      if let Some(steer) = queued
        .as_array()
        .and_then(|items| items.iter().find(|item| mode_of(item) == Some("steer")))
      {
        return submission_id_of(steer).map(Some);
      }
      let Some(index) = find_item(&items, id)? else {
        return Ok(None);
      };
      let item = items.child(index)?;
      let value = item.value()?;
      let Some(origin) = value.get("origin") else {
        return Ok(None);
      };
      let InputOrigin::Report { report } = from_json(origin)? else {
        return Ok(None);
      };
      if mode_of(&value) != Some("followUp") || value.get("entry").is_some() || !eligible(&report) {
        return Ok(None);
      }
      item.set("mode", to_json(&"steer")?)?;
      Ok(Some(id))
    }
    .boxed()
  }
}

fn inbox_checkpoint_when(value: &JsonObject, _ops: &[Op], _info: CheckpointInfo) -> bool {
  value
    .get("items")
    .and_then(JsonValue::as_array)
    .is_some_and(<[JsonValue]>::is_empty)
}

/// The `pi.inbox` document token (TS `InboxDoc`).
pub static INBOX_DOC: ConversationDoc<InboxState> = if let Ok(token) = ConversationDoc::define(
  DocDefinition {
    kind: "pi.inbox",
    version: 1,
    initial: InboxState::default,
    migrate: None,
    checkpoint_when: Some(inbox_checkpoint_when),
  },
  LatestFork::Initial,
) {
  token
} else {
  panic!("invalid pi.inbox definition")
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueModes {
  pub steering_mode: QueueMode,
  pub follow_up_mode: QueueMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundaryAt {
  PostTools,
  Final,
}

impl BoundaryAt {
  fn takes_follow_ups(self, reset: bool) -> bool {
    self == Self::Final || reset
  }
}

#[derive(Debug, Clone)]
pub struct Boundary {
  pub conversation_id: ConversationId,
  pub inbox: Draft,
  pub steering_mode: QueueMode,
  pub follow_up_mode: QueueMode,
  pub head: Option<EntryId>,
}

impl Boundary {
  /// # Errors
  pub fn items(&self) -> SessionResult<Draft> {
    Ok(self.inbox.child("items")?)
  }

  /// # Errors
  pub fn is_empty(&self) -> SessionResult<bool> {
    Ok(self.items()?.is_empty()?)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HumanInput {
  Standard,
  Custom,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundaryResult {
  pub users: Vec<SubmissionId>,
  pub human: Option<HumanInput>,
  pub reset: bool,
}

/// # Errors
pub async fn prepare_boundary(
  tx: &Tx,
  conversation_id: ConversationId,
  modes: QueueModes,
) -> SessionResult<Boundary> {
  let head = tx
    .latest_head_marker(conversation_id)
    .await?
    .and_then(|marker| marker.head);
  let inbox = tx.doc(&INBOX_DOC, conversation_id).await?;
  Ok(Boundary {
    conversation_id,
    inbox,
    steering_mode: modes.steering_mode,
    follow_up_mode: modes.follow_up_mode,
    head,
  })
}

fn mode_of(item: &JsonValue) -> Option<&str> {
  item.get("mode").and_then(JsonValue::as_str)
}

fn submission_id_of(item: &JsonValue) -> SessionResult<SubmissionId> {
  Ok(from_json(&item["id"])?)
}

fn is_write_item(item: &JsonValue) -> bool {
  mode_of(item) == Some("write")
}

fn remove_item_at(items: &Draft, index: usize) -> Result<(), TrackerError> {
  items
    .splice(index_i64(index), 1, Vec::<JsonValue>::new())
    .map(|_| ())
}

fn unanswered(reason: &str) -> SubmissionSettlement {
  SubmissionSettlement::Unanswered {
    reason: reason.to_owned(),
    detail: None,
  }
}

/// # Errors
pub async fn apply_boundary(
  tx: &Tx,
  boundary: &mut Boundary,
  at: BoundaryAt,
  now: u64,
) -> SessionResult<BoundaryResult> {
  let conversation_id = boundary.conversation_id;
  let items_draft = boundary.items()?;
  let items_value = items_draft.value()?;
  let items = items_value.as_array().unwrap_or_default();
  let reset = has_queued_reset(items);
  let pick = |mode: &str, queue_mode: QueueMode| -> Vec<usize> {
    let indexes = items
      .iter()
      .enumerate()
      .filter(|(_, item)| mode_of(item) == Some(mode))
      .map(|(index, _)| index);
    match queue_mode {
      QueueMode::All => indexes.collect(),
      QueueMode::OneAtATime => indexes.take(1).collect(),
    }
  };
  let writes = pick("write", QueueMode::All);
  let mut users = pick("steer", boundary.steering_mode);
  if at.takes_follow_ups(reset) {
    users.extend(pick("followUp", boundary.follow_up_mode));
  }
  users.sort_unstable();

  for &index in &writes {
    let item = &items[index];
    let id = submission_id_of(item)?;
    let draft: EntryDraft = from_json(&item["entry"])?;
    if is_stale(boundary, &draft) {
      tx.settle_submission(id, unanswered("stale"))?;
      continue;
    }
    let head = draft.head;
    let entry = tx.append_entry(conversation_id, draft).await?;
    if let Some(head) = head {
      boundary.head = Some(match head {
        EntryHead::SelfEntry => entry.id,
        EntryHead::Entry(head) => head,
      });
    }
    tx.place_submission(id, entry.id)?;
  }
  let mut placed = Vec::with_capacity(users.len());
  let mut human = None;
  for &index in &users {
    let item = &items[index];
    let id = submission_id_of(item)?;
    let input = PlacedInput {
      content: from_json(&item["content"])?,
      entry: item.get("entry").map(from_json).transpose()?,
      origin: if let Some(origin) = item.get("origin") {
        from_json(origin)?
      } else {
        user_origin()
      },
    };
    human = human.or_else(|| input.human());
    let entry = append_input(tx, conversation_id, input, now).await?;
    tx.place_submission(id, entry)?;
    placed.push(id);
  }
  let mut removed: Vec<usize> = writes.into_iter().chain(users).collect();
  removed.sort_unstable_by(|a, b| b.cmp(a));
  for index in removed {
    remove_item_at(&items_draft, index)?;
  }
  Ok(BoundaryResult {
    users: placed,
    human,
    reset,
  })
}

pub(crate) struct PlacedInput {
  pub content: UserContent,
  pub entry: Option<InputEntry>,
  pub origin: InputOrigin,
}

impl PlacedInput {
  pub(crate) fn human(&self) -> Option<HumanInput> {
    if self.origin != InputOrigin::User {
      return None;
    }
    Some(if self.entry.is_some() {
      HumanInput::Custom
    } else {
      HumanInput::Standard
    })
  }
}

/// # Errors
pub(crate) async fn append_input(
  tx: &Tx,
  conversation_id: ConversationId,
  input: PlacedInput,
  now: u64,
) -> SessionResult<EntryId> {
  let message = Message::User(UserMessage {
    content: input.content,
    timestamp: now,
  });
  if let Some(InputEntry { kind, data }) = input.entry {
    let draft = EntryDraft {
      kind,
      model: Some(vec![message]),
      data,
      head: None,
      edits: None,
    };
    return Ok(tx.append_entry(conversation_id, draft).await?.id);
  }
  let draft = TypedEntryDraft {
    model: Some(vec![message]),
    data: UserData {
      origin: input.origin,
    },
    head: None,
    edits: None,
  };
  Ok(
    tx.append_typed_entry(&USER_ENTRY, conversation_id, draft)
      .await?
      .id,
  )
}

#[must_use]
pub fn is_display_only(entry: &EntryDraft) -> bool {
  entry.model.is_none() && entry.head.is_none() && entry.edits.is_none()
}

#[must_use]
pub fn has_queued_reset(items: &[JsonValue]) -> bool {
  items
    .iter()
    .any(|item| is_write_item(item) && resets_head(&item["entry"]))
}

fn resets_head(entry: &JsonValue) -> bool {
  entry.get("head").and_then(JsonValue::as_str) == Some("self")
}

#[must_use]
pub(crate) fn has_queued_summary(items: &[JsonValue]) -> bool {
  items.iter().any(|item| {
    is_write_item(item)
      && item["entry"].get("kind").and_then(JsonValue::as_str)
        == Some(crate::entries::COMPACTION_ENTRY.kind())
  })
}

#[must_use]
pub fn is_stale(boundary: &Boundary, entry: &EntryDraft) -> bool {
  if let (Some(EntryHead::Entry(head)), Some(start)) = (entry.head, boundary.head) {
    head < start
  } else {
    false
  }
}

fn index_i64(index: usize) -> i64 {
  i64::try_from(index).unwrap_or(i64::MAX)
}

fn find_item(items: &Draft, id: SubmissionId) -> SessionResult<Option<usize>> {
  for index in 0..items.len()? {
    let item = items.child(index)?;
    if let Some(DraftItem::Value(value)) = item.get("id")? {
      if value.as_u64() == Some(id.get()) {
        return Ok(Some(index));
      }
    }
  }
  Ok(None)
}

/// # Errors
pub async fn remove_inbox_item(
  tx: &Tx,
  conversation_id: ConversationId,
  id: SubmissionId,
) -> SessionResult<()> {
  let items = tx.doc(&INBOX_DOC, conversation_id).await?.child("items")?;
  if let Some(index) = find_item(&items, id)? {
    remove_item_at(&items, index)?;
  }
  Ok(())
}

pub fn withdraw_queued_inputs(
  tx: Tx,
  conversation_id: ConversationId,
) -> BoxFuture<'static, SessionResult<()>> {
  async move {
    let items = tx.doc(&INBOX_DOC, conversation_id).await?.child("items")?;
    let values = items.value()?;
    let values = values.as_array().unwrap_or_default();
    for index in (0..values.len()).rev() {
      let item = &values[index];
      if is_write_item(item) {
        continue;
      }
      tx.settle_submission(submission_id_of(item)?, unanswered("aborted"))?;
      remove_item_at(&items, index)?;
    }
    Ok(())
  }
  .boxed()
}
