use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_types::pi_ai::{
  AssistantContentBlock, Message, StopReason, TextContent, ToolCall, ToolResultMessage,
  UserContentBlock,
};
use futures::future::BoxFuture;
use futures::FutureExt;

use crate::harness::lift::lift_calls;
use crate::harness::types::ContextView;
use crate::session::{Session, SessionError, SessionResult};
use crate::types::{
  ContextEdit, ContextEditAction, ConversationId, Cursor, EntryId, EntryQuery, EntryRecord, Storage,
};

const SCAN_PAGE_SIZE: usize = 256;
const MISSING_RESULT_TEXT: &str =
  "Tool result unavailable: history ends before this call completed.";

fn is_excluded(message: &Message) -> bool {
  match message {
    Message::Assistant(assistant) => match assistant.stop_reason {
      StopReason::Aborted | StopReason::Error | StopReason::Deferred => true,
      StopReason::Length => assistant.content.iter().all(|block| match block {
        AssistantContentBlock::Text(text) => text.text.trim().is_empty(),
        AssistantContentBlock::Thinking(_) => true,
        AssistantContentBlock::ToolCall(_) => false,
      }),
      StopReason::Stop | StopReason::ToolUse | StopReason::Pending => false,
    },
    Message::System(_) | Message::User(_) | Message::ToolResult(_) => false,
  }
}

#[derive(Clone, Debug)]
pub(crate) struct ContextBounds {
  pub(crate) head: Option<Arc<EntryRecord>>,
  pub(crate) tail: EntryId,
}

pub(crate) async fn capture_context_bounds(
  storage: &dyn Storage,
  conversation_id: ConversationId,
  cx: &Context,
  at: Option<EntryId>,
) -> SessionResult<Option<ContextBounds>> {
  let tail = match at {
    None => {
      let page = storage
        .scan_entries(&EntryQuery::new(conversation_id), 1, None, cx)
        .await?;
      let Some(tail) = page.items.first().map(|entry| entry.id) else {
        return Ok(None);
      };
      tail
    }
    Some(at) => {
      if storage.entry_in(conversation_id, at, cx).await?.is_none() {
        return Err(SessionError::error(format!(
          "Entry {at} is not visible from conversation {conversation_id}"
        )));
      }
      at
    }
  };
  let head = storage
    .find_latest_head_marker(conversation_id, Some(tail), cx)
    .await?
    .map(Arc::new);
  Ok(Some(ContextBounds { head, tail }))
}

#[derive(Debug)]
pub(crate) struct ContextRange {
  pub(crate) bounds: ContextBounds,
  entries: Vec<Arc<EntryRecord>>,
  derived: Derived,
}

#[derive(Debug)]
struct Derived {
  view: ContextView,
  edited: HashSet<EntryId>,
  settled: Vec<Arc<Message>>,
  open: Vec<Arc<Message>>,
}

pub(crate) async fn read_context_from_bounds(
  session: &Session,
  conversation_id: ConversationId,
  cx: &Context,
  bounds: Option<ContextBounds>,
  previous: Option<Arc<ContextRange>>,
) -> SessionResult<(ContextView, Option<Arc<ContextRange>>)> {
  let Some(bounds) = bounds else {
    return Ok((empty_view(), None));
  };
  let storage = session.storage().as_ref();
  let head_id = |bounds: &ContextBounds| bounds.head.as_ref().map(|head| head.id);
  let range = match previous {
    Some(previous) if head_id(&previous.bounds) == head_id(&bounds) => {
      match bounds.tail.cmp(&previous.bounds.tail) {
        Ordering::Equal => previous,
        Ordering::Less => {
          let entries = previous
            .entries
            .iter()
            .take_while(|entry| entry.id <= bounds.tail)
            .cloned()
            .collect();
          Arc::new(derive_range(bounds, entries))
        }
        Ordering::Greater => {
          let min_entry_id = EntryId::from_number(previous.bounds.tail.get() + 1);
          let added = scan_range(
            storage,
            conversation_id,
            Some(min_entry_id),
            bounds.tail,
            cx,
          )
          .await?;
          Arc::new(extend_range(&previous, bounds, added))
        }
      }
    }
    Some(_) | None => {
      let entries = scan_context(storage, conversation_id, &bounds, cx).await?;
      Arc::new(derive_range(bounds, entries))
    }
  };
  Ok((range.derived.view.clone(), Some(range)))
}

pub(crate) fn context_bounds(
  session: &Session,
  conversation_id: ConversationId,
  cx: &Context,
  at: Option<EntryId>,
) -> impl Future<Output = SessionResult<Option<ContextBounds>>> + Send + 'static {
  let storage = Arc::clone(session.storage());
  let cx = cx.clone();
  session.read_on_line(async move {
    capture_context_bounds(storage.as_ref(), conversation_id, &cx, at).await
  })
}

pub(crate) fn read_context(
  session: &Session,
  conversation_id: ConversationId,
  cx: &Context,
  at: Option<EntryId>,
) -> BoxFuture<'static, SessionResult<ContextView>> {
  let bounds = context_bounds(session, conversation_id, cx, at);
  let storage = Arc::clone(session.storage());
  let cx = cx.clone();
  async move {
    let bounds = bounds.await?;
    derive_context(storage.as_ref(), conversation_id, bounds, &cx).await
  }
  .boxed()
}

pub(crate) async fn derive_context(
  storage: &dyn Storage,
  conversation_id: ConversationId,
  bounds: Option<ContextBounds>,
  cx: &Context,
) -> SessionResult<ContextView> {
  let Some(bounds) = bounds else {
    return Ok(empty_view());
  };
  let entries = scan_context(storage, conversation_id, &bounds, cx).await?;
  Ok(derive(bounds.head.as_ref(), &entries).view)
}

fn empty_view() -> ContextView {
  ContextView {
    head: None,
    entries: Vec::new(),
    contributions: Vec::new(),
    messages: Vec::new(),
  }
}

#[must_use]
pub fn derive_view<E>(entries: &[E]) -> ContextView
where
  E: Borrow<EntryRecord> + Clone + Into<Arc<EntryRecord>>,
{
  let head = entries
    .iter()
    .rposition(|entry| entry.borrow().head.is_some());
  let from = head
    .and_then(|head| entries[head].borrow().head)
    .map_or(0, |start| {
      entries.partition_point(|entry| entry.borrow().id < start)
    });
  let head: Option<Arc<EntryRecord>> = head.map(|head| entries[head].clone().into());
  let range: Vec<Arc<EntryRecord>> = entries[from..].iter().cloned().map(Into::into).collect();
  derive(head.as_ref(), &range).view
}

fn derive(head: Option<&Arc<EntryRecord>>, entries: &[Arc<EntryRecord>]) -> Derived {
  let mut edits: HashMap<EntryId, &ContextEdit> = HashMap::new();
  for entry in entries {
    for edit in entry.edits.iter().flatten() {
      edits.insert(edit.target, edit);
    }
  }
  let active: Vec<Arc<EntryRecord>> = select_active_refs(head, entries).cloned().collect();
  let contributions: Vec<Arc<[Arc<Message>]>> = active
    .iter()
    .map(|entry| contribute(entry, edits.get(&entry.id).copied()))
    .collect();
  let edited = edits.into_keys().collect();
  project(head, active, contributions, edited, None)
}

fn project(
  head: Option<&Arc<EntryRecord>>,
  mut entries: Vec<Arc<EntryRecord>>,
  mut contributions: Vec<Arc<[Arc<Message>]>>,
  edited: HashSet<EntryId>,
  previous: Option<&Derived>,
) -> Derived {
  let mut open = previous.map_or_default(|previous| previous.open.clone());
  open.extend(
    contributions
      .iter()
      .flat_map(|messages| messages.iter().cloned()),
  );
  let settled = previous.map_or_default(|previous| previous.settled.clone());
  let (settled, open) = settle(settled, open);
  let messages = lead_with_system(
    settled
      .iter()
      .cloned()
      .chain(order_tool_results(&open))
      .collect(),
    head.map(AsRef::as_ref),
  );
  if let Some(previous) = previous {
    entries.splice(..0, previous.view.entries.iter().cloned());
    contributions.splice(..0, previous.view.contributions.iter().cloned());
  }
  Derived {
    view: ContextView {
      head: head.cloned(),
      entries,
      contributions,
      messages,
    },
    edited,
    settled,
    open,
  }
}

fn derive_range(bounds: ContextBounds, entries: Vec<Arc<EntryRecord>>) -> ContextRange {
  let derived = derive(bounds.head.as_ref(), &entries);
  ContextRange {
    bounds,
    entries,
    derived,
  }
}

fn extend_range(
  previous: &ContextRange,
  bounds: ContextBounds,
  added: Vec<Arc<EntryRecord>>,
) -> ContextRange {
  let rederive = added
    .iter()
    .any(|entry| entry.edits.is_some() || previous.derived.edited.contains(&entry.id));
  let mut entries = previous.entries.clone();
  if rederive {
    entries.extend(added);
    return derive_range(bounds, entries);
  }
  let contributions: Vec<Arc<[Arc<Message>]>> =
    added.iter().map(|entry| contribute(entry, None)).collect();
  entries.extend(added.iter().cloned());
  let derived = project(
    bounds.head.as_ref(),
    added,
    contributions,
    previous.derived.edited.clone(),
    Some(&previous.derived),
  );
  ContextRange {
    bounds,
    entries,
    derived,
  }
}

fn lead_with_system(
  mut messages: Vec<Arc<Message>>,
  head: Option<&EntryRecord>,
) -> Vec<Arc<Message>> {
  let Some(index) = messages.iter().position(|message| match message.as_ref() {
    Message::System(_) => true,
    Message::User(_) => false,
    Message::Assistant(_) | Message::ToolResult(_) => head.is_none(),
  }) else {
    return messages;
  };
  if matches!(messages[index].as_ref(), Message::System(_)) {
    messages[..=index].rotate_right(1);
  }
  messages
}

fn contribute(entry: &EntryRecord, edit: Option<&ContextEdit>) -> Arc<[Arc<Message>]> {
  let contributed: &[Message] = match edit.map(|edit| &edit.action) {
    Some(ContextEditAction::Omit) => return Arc::new([]),
    Some(ContextEditAction::Replace { messages }) => messages,
    None => entry.model.as_deref().unwrap_or_default(),
  };
  contributed
    .iter()
    .filter(|message| !is_excluded(message))
    .cloned()
    .map(Arc::new)
    .collect()
}

fn settle(
  mut settled: Vec<Arc<Message>>,
  mut open: Vec<Arc<Message>>,
) -> (Vec<Arc<Message>>, Vec<Arc<Message>>) {
  let last = open
    .iter()
    .rposition(|message| matches!(message.as_ref(), Message::Assistant(_)));
  if let Some(last) = last.filter(|&last| last > 0) {
    let rest = open.split_off(last);
    settled.extend(order_tool_results(&open));
    return (settled, rest);
  }
  (settled, open)
}

pub(crate) async fn active_entries(
  storage: &dyn Storage,
  conversation_id: ConversationId,
  bounds: Option<&ContextBounds>,
  cx: &Context,
) -> SessionResult<Vec<Arc<EntryRecord>>> {
  let Some(bounds) = bounds else {
    return Ok(Vec::new());
  };
  let range = scan_context(storage, conversation_id, bounds, cx).await?;
  Ok(
    select_active_refs(bounds.head.as_ref(), &range)
      .cloned()
      .collect(),
  )
}

async fn scan_context(
  storage: &dyn Storage,
  conversation_id: ConversationId,
  bounds: &ContextBounds,
  cx: &Context,
) -> SessionResult<Vec<Arc<EntryRecord>>> {
  let start = bounds.head.as_ref().and_then(|head| head.head);
  scan_range(storage, conversation_id, start, bounds.tail, cx).await
}

async fn scan_range(
  storage: &dyn Storage,
  conversation_id: ConversationId,
  min_entry_id: Option<EntryId>,
  max_entry_id: EntryId,
  cx: &Context,
) -> SessionResult<Vec<Arc<EntryRecord>>> {
  let query = EntryQuery {
    conversation_id,
    min_entry_id,
    max_entry_id: Some(max_entry_id),
    order: None,
  };
  let mut range = Vec::new();
  let mut cursor: Option<Cursor> = None;
  loop {
    let page = storage
      .scan_entries(&query, SCAN_PAGE_SIZE, cursor.as_ref(), cx)
      .await?;
    range.extend(page.items.into_iter().map(Arc::new));
    cursor = page.next;
    if cursor.is_none() {
      break;
    }
  }
  range.reverse();
  Ok(range)
}

fn select_active_refs<'a>(
  head: Option<&'a Arc<EntryRecord>>,
  range: &'a [Arc<EntryRecord>],
) -> impl Iterator<Item = &'a Arc<EntryRecord>> {
  let marker = head.is_some();
  head.into_iter().chain(
    range
      .iter()
      .filter(move |entry| !marker || entry.head.is_none()),
  )
}

#[must_use]
pub fn order_tool_results(messages: &[Arc<Message>]) -> Vec<Arc<Message>> {
  let mut ordered = Vec::with_capacity(messages.len());
  for (index, message) in messages.iter().enumerate() {
    if matches!(message.as_ref(), Message::ToolResult(_)) {
      continue;
    }
    ordered.push(Arc::clone(message));
    let Message::Assistant(assistant) = message.as_ref() else {
      continue;
    };
    let mut calls = assistant.tool_calls().peekable();
    if calls.peek().is_none() {
      continue;
    }
    let mut results: HashMap<&str, &Arc<Message>> = HashMap::new();
    for candidate in &messages[index + 1..] {
      match candidate.as_ref() {
        Message::Assistant(_) => break,
        Message::ToolResult(result) => {
          results
            .entry(result.tool_call_id.as_str())
            .or_insert(candidate);
        }
        Message::System(_) | Message::User(_) => {}
      }
    }
    for call in calls {
      ordered.push(match results.get(call.id.as_str()) {
        Some(result) => Arc::clone(result),
        None => Arc::new(missing_result(call, assistant.timestamp)),
      });
    }
  }
  lift_calls(&mut ordered);
  ordered
}

fn missing_result(call: &ToolCall, timestamp: u64) -> Message {
  let mut details = eukhe_types::pi_ai::JsonObject::new();
  details.insert("reason".to_owned(), "missing_result".into());
  Message::ToolResult(ToolResultMessage {
    tool_call_id: call.id.clone(),
    tool_name: call.name.clone(),
    content: vec![UserContentBlock::Text(TextContent {
      text: std::sync::Arc::from(MISSING_RESULT_TEXT),
      ..TextContent::default()
    })],
    details: Some(details.into()),
    usage: None,
    nested_calls: None,
    is_error: true,
    timestamp,
    duration_ms: None,
  })
}
