use std::sync::Arc;

use eukhe_ai::utils::transcript::get_current_system_message;
use eukhe_chord::context::Context;
use eukhe_durable::harness::types::{HookApi, HookResult, RequestMessages};
use eukhe_durable::harness::{Harness, LiveRun, LIVE_DOC};
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{ConversationId, EntryId, EntryRecord};
use eukhe_types::pi_ai::{
  CacheBreakpoint, Message, TextContent, UserContent, UserContentBlock, UserMessage,
};

use super::docs::{write, CallState, CALL_DOC, LOGGED_DOC};
use super::lines::{entry_line_count, lead_of, Lead};
use super::tools::memory_error;
use super::{pinned_call, OptChat};
use crate::orchestration::autonomous::read_doc;
use crate::session::memory::MemoryRole;

pub(super) async fn transform(
  chat: Arc<OptChat>,
  request: RequestMessages,
  api: HookApi,
  cx: Context,
) -> HookResult<RequestMessages> {
  let messages = shape(
    &chat,
    api.conversation_id(),
    request.messages,
    Caller::Turn,
    &cx,
  )
  .await?;
  Ok(Some(RequestMessages {
    messages,
    force_tool: request.force_tool,
  }))
}

const IDLE_KEY: &str = "idle";

#[derive(Clone, Copy)]
enum Caller {
  Turn,
  Side,
}

impl OptChat {
  /// # Errors
  pub(crate) async fn side_request(
    &self,
    conversation: ConversationId,
    messages: Vec<Message>,
    cx: &Context,
  ) -> SessionResult<Vec<Message>> {
    let messages = messages.into_iter().map(Arc::new).collect();
    let shaped = shape(self, conversation, messages, Caller::Side, cx).await?;
    Ok(shaped.into_iter().map(Arc::unwrap_or_clone).collect())
  }
}

async fn shape(
  chat: &OptChat,
  conversation: ConversationId,
  messages: Vec<Arc<Message>>,
  caller: Caller,
  cx: &Context,
) -> SessionResult<Vec<Arc<Message>>> {
  let harness = chat.harness.require()?;
  let root = match chat.role {
    MemoryRole::Root => {
      if !is_root_conversation(&harness, conversation, cx).await? {
        return Ok(messages);
      }
      let run = live_run(&harness, conversation, cx).await?;
      match (run, caller) {
        (Some(run), Caller::Turn | Caller::Side) => Some(run_key(&run)),
        (None, Caller::Side) => Some(IDLE_KEY.to_owned()),
        (None, Caller::Turn) => return Ok(messages),
      }
    }
    MemoryRole::Subagent => None,
  };
  let Some(handle) = harness.conversation(conversation, cx).await? else {
    return Ok(messages);
  };
  let captured = handle.capture_context(cx).await?;
  if chat.memory.is_session() && chat.memory.selected(Some(conversation)).is_err() {
    chat.flush(cx).await?;
  }
  let thread = chat.pin_thread(conversation)?;
  let pinned = pinned_call(&harness, conversation, cx)
    .await?
    .filter(|call| {
      call.thread.as_ref() == Some(&thread)
        && call.pieces.iter().map(String::len).sum::<usize>() as u64
          <= eukhe_types::daemon::MEMORY_VIEW_CEILING
    });
  let Some(key) = root else {
    let view = captured.view(cx).await?;
    let call = if let Some(call) = pinned {
      call
    } else {
      pin(chat, &harness, conversation, Pinned::Subagent, cx).await?
    };
    let state_rows: Vec<&Message> = view
      .entries
      .iter()
      .zip(&view.contributions)
      .filter(|(entry, _)| lead_of(entry) == Lead::State)
      .flat_map(|(_, contributed)| contributed.iter().map(AsRef::as_ref))
      .collect();
    return Ok(request_messages(&call, messages, 0, |message| {
      state_rows.contains(&message)
    }));
  };
  let head = captured.head();
  let call = match pinned {
    Some(call) if call.run_key.is_some() && call.head == head => {
      if call.run_key.as_deref() == Some(key.as_str()) {
        call
      } else {
        let call = CallState {
          run_key: Some(key),
          ..call
        };
        commit_call(&harness, conversation, &call, cx).await?;
        chat.wake();
        call
      }
    }
    Some(_) | None => {
      let view = captured.view(cx).await?;
      chat.flush(cx).await?;
      let logged = read_doc(&harness, &LOGGED_DOC, conversation, cx)
        .await?
        .and_then(|state| state.through);
      let verbatim = verbatim_lines(&view.entries, logged)?;
      let pinned = Pinned::Root {
        run_key: key,
        head,
        verbatim,
      };
      let call = pin(chat, &harness, conversation, pinned, cx).await?;
      chat.wake();
      call
    }
  };
  Ok(root_request(&call, messages))
}

fn verbatim_lines(entries: &[Arc<EntryRecord>], logged: Option<EntryId>) -> SessionResult<u64> {
  let Some(through) = logged else {
    return Ok(0);
  };
  entries
    .iter()
    .filter(|entry| entry.id <= through)
    .map(|entry| entry_line_count(entry).map(|count| count as u64))
    .sum()
}

pub(crate) async fn is_root_conversation(
  harness: &Harness,
  conversation: ConversationId,
  cx: &Context,
) -> SessionResult<bool> {
  let storage = Arc::clone(harness.storage());
  let line_cx = cx.clone();
  let record = harness
    .read_on_line(async move { Ok(storage.conversation(conversation, &line_cx).await?) })
    .await?;
  Ok(record.is_some_and(|record| record.owner.is_none()))
}

pub(super) async fn live_run(
  harness: &Harness,
  conversation: ConversationId,
  cx: &Context,
) -> SessionResult<Option<LiveRun>> {
  Ok(
    read_doc(harness, &LIVE_DOC, conversation, cx)
      .await?
      .and_then(|state| state.run),
  )
}

pub(super) fn run_key(run: &LiveRun) -> String {
  if let Some(input) = run.inputs.first() {
    format!("input:{input}")
  } else {
    format!("task:{}", run.task_id)
  }
}

pub(super) async fn run_start(
  harness: &Harness,
  run: &LiveRun,
  cx: &Context,
) -> SessionResult<Option<EntryId>> {
  let Some(&input) = run.inputs.first() else {
    return Ok(None);
  };
  let storage = Arc::clone(harness.storage());
  let line_cx = cx.clone();
  let record = harness
    .read_on_line(async move { Ok(storage.submission(input, &line_cx).await?) })
    .await?;
  Ok(record.and_then(|record| record.state.entry()))
}

enum Pinned {
  Subagent,
  Root {
    run_key: String,
    head: Option<EntryId>,
    verbatim: u64,
  },
}

async fn pin(
  chat: &OptChat,
  harness: &Harness,
  conversation: ConversationId,
  pinned: Pinned,
  cx: &Context,
) -> SessionResult<CallState> {
  let within = chat.settings.manager().get_memory_settle_timeout();
  let (run_key, head, verbatim) = match pinned {
    Pinned::Subagent => (None, None, 0),
    Pinned::Root {
      run_key,
      head,
      verbatim,
    } => (Some(run_key), head, verbatim),
  };
  let rendered = chat
    .memory
    .selected(Some(conversation))
    .map_err(|error| memory_error(&error))?
    .settled_history(within, verbatim)
    .await
    .map_err(|error| memory_error(&error))?;
  let pieces = if rendered.text.is_empty() {
    Vec::new()
  } else {
    rendered.pieces()
  };
  let call = CallState {
    thread: Some(chat.pin_thread(conversation)?),
    run_key,
    head,
    pieces,
    through: rendered.messages,
    timestamp: now_millis(),
  };
  commit_call(harness, conversation, &call, cx).await?;
  Ok(call)
}

async fn commit_call(
  harness: &Harness,
  conversation: ConversationId,
  call: &CallState,
  cx: &Context,
) -> SessionResult<()> {
  let pinned = call.clone();
  harness
    .commit(
      move |tx| async move {
        let draft = tx.doc(&CALL_DOC, conversation).await?;
        write(&draft, &pinned, &["runKey", "head", "thread"])
      },
      cx,
    )
    .await?;
  Ok(())
}

fn history_blocks(call: &CallState, mark: impl Fn(usize) -> bool) -> Vec<UserContentBlock> {
  call
    .pieces
    .iter()
    .enumerate()
    .map(|(at, text)| {
      UserContentBlock::Text(TextContent {
        text: text.clone().into(),
        text_signature: None,
        cache_breakpoint: mark(at).then_some(CacheBreakpoint::Ephemeral),
      })
    })
    .collect()
}

pub(crate) fn root_request(call: &CallState, mut messages: Vec<Arc<Message>>) -> Vec<Arc<Message>> {
  if call.pieces.is_empty() {
    return messages;
  }
  let mut view = history_blocks(call, |at| at + 1 == call.pieces.len());
  let first_user = messages
    .iter()
    .position(|message| matches!(**message, Message::User(_)));
  if let Some(Message::User(user)) = first_user.map(|at| Arc::make_mut(&mut messages[at])) {
    let content = std::mem::replace(&mut user.content, UserContent::Text(String::new()));
    match content {
      UserContent::Text(text) => {
        view.push(UserContentBlock::Text(TextContent::new(text)));
      }
      UserContent::Blocks(blocks) => view.extend(blocks),
    }
    user.content = UserContent::Blocks(view);
  } else {
    let at = messages
      .iter()
      .take_while(|message| matches!(message.as_ref(), Message::System(_)))
      .count();
    messages.insert(
      at,
      Arc::new(Message::User(UserMessage {
        content: UserContent::Blocks(view),
        timestamp: call.timestamp,
      })),
    );
  }
  messages
}

pub(crate) fn request_messages(
  call: &CallState,
  mut messages: Vec<Arc<Message>>,
  start: usize,
  is_state: impl Fn(&Message) -> bool,
) -> Vec<Arc<Message>> {
  let mut run = messages.split_off(start.min(messages.len()));
  let mut systems: Vec<Arc<Message>> = messages
    .into_iter()
    .filter(|message| matches!(**message, Message::System(_)))
    .collect();
  let lead = run
    .iter()
    .take_while(|message| matches!(message.as_ref(), Message::User(_) | Message::System(_)))
    .count();
  let rest = run.split_off(lead);
  let mut texts: Vec<String> = Vec::new();
  let mut images: Vec<UserContentBlock> = Vec::new();
  let mut state_rows: Vec<Arc<Message>> = Vec::new();
  for message in run {
    if matches!(*message, Message::System(_)) {
      systems.push(message);
      continue;
    }
    if is_state(&message) {
      state_rows.push(message);
      continue;
    }
    let Message::User(user) = message.as_ref() else {
      continue;
    };
    match &user.content {
      UserContent::Text(text) => texts.push(text.clone()),
      UserContent::Blocks(blocks) => {
        let mut text = String::new();
        for block in blocks {
          match block {
            UserContentBlock::Text(block) => {
              if !text.is_empty() {
                text.push('\n');
              }
              text.push_str(&block.text);
            }
            image @ UserContentBlock::Image(_) => images.push(image.clone()),
          }
        }
        texts.push(text);
      }
    }
  }
  let mut parts = history_blocks(call, |at| at + 1 < call.pieces.len());
  texts.retain(|text| !text.is_empty());
  let text = texts.join("\n\n");
  if !text.is_empty() {
    parts.push(UserContentBlock::Text(TextContent::new(text)));
  }
  parts.extend(images);
  if let Some(UserContentBlock::Text(end)) = parts
    .iter_mut()
    .rev()
    .find(|part| matches!(part, UserContentBlock::Text(_)))
  {
    end.cache_breakpoint = Some(CacheBreakpoint::Ephemeral);
  }
  let system = get_current_system_message(&systems);
  let mut out = Vec::with_capacity(2 + state_rows.len() + rest.len());
  out.extend(system.map(|system| Arc::new(Message::System(system))));
  out.push(Arc::new(Message::User(UserMessage {
    content: UserContent::Blocks(parts),
    timestamp: call.timestamp,
  })));
  out.extend(state_rows);
  out.extend(rest);
  out
}

fn now_millis() -> u64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |elapsed| {
      u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
    })
}
