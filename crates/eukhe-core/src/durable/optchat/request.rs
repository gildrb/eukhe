//! The request of a call (§3.3, §6). Each session is its own thread: a
//! root conversation's request is its own transcript, verbatim (the
//! assistant's text, tool calls, tool results, images), compacted by the
//! session's compaction only when its context fills. When the transcript
//! has no pinned view yet, or a new head (a compaction or a reset ran),
//! the call waits until everything the log may hold is in the session's
//! chat log, renders the settled view, keeps only its lines of the history
//! that scrolled out of the transcript, and pins them in
//! `eukhe.optchat.call` under that head. Every request then sends the
//! pinned lines ahead of the transcript, across tool rounds, runs and a
//! crash, until the next head: between two compactions the request only
//! grows at its end, so its prompt-cache prefix holds. A subagent pins one
//! view for its whole conversation and logs nothing.

use std::sync::Arc;

use eukhe_ai::utils::transcript::get_current_system_message;
use eukhe_chord::context::Context;
use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::harness::types::{HookApi, HookResult, RequestMessages};
use eukhe_durable::harness::{Harness, LiveRun, LIVE_DOC};
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{ConversationId, EntryId, EntryRecord};
use eukhe_types::pi_ai::{
    CacheBreakpoint, Message, TextContent, UserContent, UserContentBlock, UserMessage,
};

use super::docs::{decode, write, CallState, CALL_DOC, LOGGED_DOC};
use super::lines::{entry_line_count, lead_of, Lead};
use super::tools::memory_error;
use super::OptChat;
use crate::memory::MemoryRole;

/// The `before_request` transform of one request.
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

/// The run key a side request pins a root's view under while no run is
/// live: the next run takes the view over, as a run takes over the view of
/// the run before it.
const IDLE_KEY: &str = "idle";

/// Which request the messages are shaped for.
#[derive(Clone, Copy)]
enum Caller {
    /// A generation's request: a root conversation's only while its run
    /// is live.
    Turn,
    /// A side request that continues the conversation's next turn
    /// ([`OptChat::side_request`]).
    Side,
}

impl OptChat {
    /// The messages of a side request that continues the next turn of
    /// `conversation` (`messages`: its committed context): the shape that
    /// turn's request gets. An idle root conversation pins its view under
    /// its current head as a run would; the next run takes it over, so the
    /// side request and the turn lead with the same view.
    ///
    /// # Errors
    ///
    /// Session reads and commits; the chat memory's render.
    pub(crate) async fn side_request(
        &self,
        conversation: ConversationId,
        messages: Vec<Message>,
        cx: &Context,
    ) -> SessionResult<Vec<Message>> {
        // Each message has one owner here: wrapping and unwrapping moves it.
        let messages = messages.into_iter().map(Arc::new).collect();
        let shaped = shape(self, conversation, messages, Caller::Side, cx).await?;
        Ok(shaped.into_iter().map(Arc::unwrap_or_clone).collect())
    }
}

/// The request messages of `conversation` for `caller`: `messages` as they
/// are, or led by the pinned view.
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
    let view = handle
        .context(cx, eukhe_durable::harness::types::ContextOptions::default())
        .await?;
    // Older builds could pin an oversized view while summaries lagged.
    let pinned = call_state(&harness, conversation, cx)
        .await?
        .filter(|call| {
            call.pieces.iter().map(String::len).sum::<usize>() as u64
                <= eukhe_types::daemon::MEMORY_VIEW_CEILING
        });
    let Some(key) = root else {
        let call = match pinned {
            Some(call) => call,
            None => pin(chat, &harness, conversation, Pinned::Subagent, cx).await?,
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
    let head = view.head.as_ref().map(|head| head.id);
    let call = match pinned {
        // The transcript has the head the view was rendered under: nothing
        // more scrolled out of it, so the view stays byte-identical and
        // the request only grows at its end. A new run takes it over.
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
            // Everything the log may hold is in it before the view
            // renders; the view keeps only what the transcript no longer
            // holds verbatim.
            chat.flush().await?;
            let logged = logged_through(&harness, conversation, cx).await?;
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

/// The chat log lines the transcript still holds verbatim: those of its
/// context entries the log holds (through the logger's cursor `logged`;
/// before a run pins, the logger holds the run's own entries back). The
/// view keeps only the lines before these.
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

async fn snapshot<T: serde::Serialize + serde::de::DeserializeOwned + 'static>(
    harness: &Harness,
    token: &ConversationDoc<T>,
    conversation: ConversationId,
    cx: &Context,
) -> SessionResult<Option<T>> {
    harness
        .snapshot(token, conversation, cx)
        .await?
        .as_ref()
        .map(decode)
        .transpose()
}

/// The last entry of `conversation` the chat log holds, if any.
async fn logged_through(
    harness: &Harness,
    conversation: ConversationId,
    cx: &Context,
) -> SessionResult<Option<EntryId>> {
    Ok(snapshot(harness, &LOGGED_DOC, conversation, cx)
        .await?
        .and_then(|state| state.through))
}

/// Whether `conversation` is a root conversation of the session (no task
/// owns it): only those start from the view and are logged.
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

/// The conversation's live run, when busy.
pub(super) async fn live_run(
    harness: &Harness,
    conversation: ConversationId,
    cx: &Context,
) -> SessionResult<Option<LiveRun>> {
    Ok(snapshot(harness, &LIVE_DOC, conversation, cx)
        .await?
        .and_then(|state| state.run))
}

/// The pinned call of `conversation`, if any.
pub(super) async fn call_state(
    harness: &Harness,
    conversation: ConversationId,
    cx: &Context,
) -> SessionResult<Option<CallState>> {
    snapshot(harness, &CALL_DOC, conversation, cx).await
}

/// A run's key: its first input (`pi.live.run.inputs[0]`), or its task for
/// a run without input.
pub(super) fn run_key(run: &LiveRun) -> String {
    match run.inputs.first() {
        Some(input) => format!("input:{input}"),
        None => format!("task:{}", run.task_id),
    }
}

/// The entry that starts a run: the placed entry of its first input.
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

/// Whom a pinned view is for.
enum Pinned {
    /// A subagent: the whole view, once for its conversation.
    Subagent,
    /// A root run: only the lines of the history that scrolled out of its
    /// transcript (headed by `head`), the lines before the last `verbatim`
    /// messages of the log.
    Root {
        run_key: String,
        head: Option<EntryId>,
        verbatim: u64,
    },
}

/// Render the settled view of what the call shows (§6) and pin it as the
/// call of `conversation`: a subagent's is the whole view; a root's only
/// the history that scrolled out of its transcript. The chat summarizes
/// those lines now if it has not yet (the due mark): nothing is summarized
/// before a call shows it.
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
        .settled_history(within, verbatim)
        .await
        .map_err(|error| memory_error(&error))?;
    let pieces = if rendered.text.is_empty() {
        Vec::new()
    } else {
        rendered.pieces()
    };
    let call = CallState {
        run_key,
        head,
        pieces,
        through: rendered.messages,
        timestamp: now_millis(),
    };
    commit_call(harness, conversation, &call, cx).await?;
    Ok(call)
}

/// Commit `call` as the call of `conversation`.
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
                write(&draft, &pinned, &["runKey", "head"])
            },
            cx,
        )
        .await?;
    Ok(())
}

fn history_blocks(call: &CallState, mark: impl Fn(usize) -> bool) -> Vec<UserContentBlock> {
    call.pieces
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

/// A root call's request: the session's own transcript as the harness
/// built it (every turn verbatim, its images too, after the session's
/// compaction when one ran), with the pinned view of the older history
/// leading its first user message, marked at its end. Without such
/// history the transcript goes unchanged. Only the first user message is
/// copied, to change it.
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

/// A subagent's request (§6): the system messages before its leading user
/// rows replayed into ONE system message; then ONE user message holding the
/// view pieces (the first marked at the view's last whole block) and ONE
/// text block with its leading user texts (its task, reports) joined by a
/// blank line, their images after it, its last text block marked as the
/// request's end; then any harness state among those leading rows; then
/// the rest of the conversation. Messages before `start` are dropped. The
/// leading user rows are read, not copied; the others are shared.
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
