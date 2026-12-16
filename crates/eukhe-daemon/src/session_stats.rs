//! `get_session_stats` over the worker session store: port of
//! `AgentSession.getSessionStats` / `getContextUsage` (TS
//! `core/agent-session.ts`, shapes from `core/session-stats.ts`) and the
//! `estimateContextTokens` / `estimateTokens` walk from `core/compaction`,
//! so the same code serves scripted and real engine sessions. The rows are
//! wire JSON, counted with the session model's tokenizer
//! ([`ContextMeter`]).

use std::borrow::Borrow;
use std::path::Path;

use crate::types::{message_role, BlockKind, MessageRole};
use eukhe_core::session::window::WindowStats;
use eukhe_tokens::MessageParts;
use serde_json::{json, Value};

use eukhe_types::usage::{calculate_context_tokens, valid_assistant_usage};

use crate::session_store::{EntryType, SessionFile};
use crate::state_getters::ContextMeter;

/// Compute the `get_session_stats` response data for one session file.
/// `meter` is the engine model's context window and tokenizer; `None`
/// omits `contextUsage`, matching TS sessions without a model.
///
/// TS `getSessionStats` sums `state.messages` — the in-memory
/// conversation, which after a compaction holds only what the latest
/// compaction kept (the session reloads at the boundary, so the
/// pre-boundary ancestry is gone from the active transcript; the
/// saved-list rows and the `/context` totals stay whole-file cumulative
/// on their own walks). TS `buildSessionContext` walks the leaf-to-root
/// PATH only, so the token/cost totals walk the ACTIVE BRANCH
/// (gap-bridged: a ghost-parent gap — one lost append — never drops
/// spend the session really logged) from the latest compaction's
/// `firstKeptEntryId` onward: a `branch_to` that moved away from a fork
/// leaves the abandoned sibling rows OUT of the rebuilt in-memory list,
/// and a compaction sitting on that abandoned branch never bounds the
/// active one. The summarizer's own usage rides the `compaction` entry,
/// never a message, so it stays out of the active totals. `contextUsage`
/// keeps the strict branch — the context count mirrors what the model
/// actually sees.
#[must_use]
pub fn session_stats(store: &SessionFile, meter: Option<&ContextMeter>) -> Value {
    let (durable_messages, boundary) = kept_region_messages(store);
    let mut counts = count_messages(durable_messages);
    // A windowed store never loads the discarded prefix, but without a
    // compaction boundary the kept region covers the whole chain: TS
    // `getSessionStats` sums `state.messages`, which still holds those
    // rows — the window is a load optimization, not a session state, so
    // the active totals must equal the full store's walk. The window
    // walk's older-path stats carry exactly the discarded prefix's
    // on-chain spend (attribution-folded). With a boundary, the retained
    // region IS the kept region: the discarded prefix is pre-cut
    // ancestry TS drops, and nothing is added.
    if let (None, Some(window)) = (boundary, &store.window) {
        let older = &window.older_path_stats;
        counts.user_messages = counts.user_messages.saturating_add(older.user_messages);
        counts.assistant_messages = counts
            .assistant_messages
            .saturating_add(older.assistant_messages);
        counts.tool_results = counts.tool_results.saturating_add(older.tool_results);
        counts.tool_calls = counts.tool_calls.saturating_add(older.tool_calls);
        counts.input = counts.input.saturating_add(older.input);
        counts.output = counts.output.saturating_add(older.output);
        counts.cache_read = counts.cache_read.saturating_add(older.cache_read);
        counts.cache_write = counts.cache_write.saturating_add(older.cache_write);
        counts.cost += older.cost;
        counts.total_messages = counts.total_messages.saturating_add(older.total_messages);
    }
    let mut stats = totals(Some(&store.path), store.session_id(), &counts);
    if let Some(usage) = store_context_usage(store, meter) {
        stats["contextUsage"] = usage;
    }
    stats
}

/// The stored and live stats share the same wire order, including a null
/// session file for an in-memory conversation.
pub(crate) fn totals(path: Option<&Path>, session_id: &str, counts: &WindowStats) -> Value {
    let total = counts
        .input
        .saturating_add(counts.output)
        .saturating_add(counts.cache_read)
        .saturating_add(counts.cache_write);
    json!({
        "sessionFile": path.map(Path::to_string_lossy),
        "sessionId": session_id,
        "userMessages": counts.user_messages,
        "assistantMessages": counts.assistant_messages,
        "toolCalls": counts.tool_calls,
        "toolResults": counts.tool_results,
        "totalMessages": counts.total_messages,
        "tokens": {
            "input": counts.input,
            "output": counts.output,
            "cacheRead": counts.cache_read,
            "cacheWrite": counts.cache_write,
            "total": total,
        },
        "cost": counts.cost,
    })
}

/// Count a displayed row and pass assistant rows to transcript accounting.
pub(crate) fn count_row(mut counts: WindowStats, message: &Value) -> (WindowStats, Option<&Value>) {
    counts.total_messages += 1;
    match message_role(message) {
        Some(MessageRole::User) => counts.user_messages += 1,
        Some(MessageRole::Assistant) => {
            counts.assistant_messages += 1;
            counts.tool_calls += tool_call_count(message);
            return (counts, Some(message));
        }
        Some(MessageRole::ToolResult) => counts.tool_results += 1,
        Some(MessageRole::Custom | MessageRole::Other) | None => {}
    }
    (counts, None)
}

/// The stored and RPC transcripts charge their own assistant rows.
pub(crate) fn count_messages(
    messages: impl IntoIterator<Item = impl Borrow<Value>>,
) -> WindowStats {
    messages
        .into_iter()
        .fold(WindowStats::default(), |counts, row| {
            let (mut counts, assistant) = count_row(counts, row.borrow());
            if let Some(usage) = assistant.and_then(|message| message.get("usage")) {
                counts.record_usage(usage);
            }
            counts
        })
}

/// The messages TS `state.messages` holds after the latest compaction:
/// TS `buildSessionContext` walks the leaf-to-root PATH (the active
/// branch only) and keeps the messages from the latest compaction's
/// `firstKeptEntryId` onward — a sibling branch written after the
/// boundary (a `branch_to` moved away from it) is NOT in the rebuilt
/// in-memory list. The walk therefore follows the active branch,
/// gap-bridged (a lost append must not drop spend the session really
/// logged — the accounting bridge), restricted to the kept region; a
/// compaction sitting off the active branch (one written on the branch
/// that was moved away from) never bounds the active list, exactly like
/// the TS path walk that only sees its own ancestry's compaction.
/// Returns the kept-region messages and the boundary position (`None`
/// without a chain compaction — the whole chain is kept).
fn kept_region_messages(store: &SessionFile) -> (impl Iterator<Item = &Value> + '_, Option<usize>) {
    let entries = store.entries();
    let chain = store.branch_bridged_positions();
    // The latest compaction ON THE CHAIN bounds the kept region (TS
    // `buildSessionContext` records the last compaction along its path);
    // its `firstKeptEntryId` names the first row the post-compaction
    // reload keeps. A torn write that lost the boundary row falls back to
    // the compaction entry itself: the rows after it are the
    // post-compaction transcript.
    let boundary = chain
        .iter()
        .rev()
        .find(|position| entries[**position].type_ == EntryType::Compaction)
        .map(|compaction| {
            entries[*compaction]
                .fields
                .get("firstKeptEntryId")
                .and_then(Value::as_str)
                .and_then(|id| chain.iter().find(|position| entries[**position].id == id))
                .unwrap_or(compaction)
        })
        .copied();
    let first = boundary.unwrap_or_default();
    let messages = chain
        .into_iter()
        .filter(move |position| *position >= first)
        .map(move |position| &entries[position])
        .filter(|entry| entry.type_ == EntryType::Message)
        .filter_map(|entry| entry.fields.get("message"));
    (messages, boundary)
}

/// `contextUsage` for one whole store (the `get_context_tree` child
/// nodes): `None` when the model's window is unknown, matching
/// `session_stats`.
pub(crate) fn store_context_usage(
    store: &SessionFile,
    meter: Option<&ContextMeter>,
) -> Option<Value> {
    let ContextMeter { window, tokenizer } = meter?;
    let branch = store.branch();
    let context_window = *window;
    // The latest compaction entry on the branch, if any (TS
    // `getLatestCompactionEntry`).
    let compaction_index = branch
        .iter()
        .rposition(|entry| entry.type_ == EntryType::Compaction);
    if let Some(compaction_index) = compaction_index {
        // Only usage from an assistant that responded after the compaction
        // boundary is trustworthy: earlier usage reflects the pre-compaction
        // context size.
        let post_compaction_usage = branch
            .iter()
            .rev()
            .take(branch.len() - compaction_index - 1)
            .filter_map(|entry| entry.fields.get("message"))
            .find_map(valid_assistant_usage);
        let usable = post_compaction_usage.is_some_and(|usage| calculate_context_tokens(usage) > 0);
        if !usable {
            return Some(json!({
                "tokens": Value::Null,
                "contextWindow": context_window,
                "percent": Value::Null,
            }));
        }
    }

    // The last valid assistant usage anchors the size. Tokenize only later messages.
    let (base, trailing) = branch
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, entry)| entry.type_ == EntryType::Message)
        .find_map(|(index, entry)| {
            let usage = valid_assistant_usage(entry.fields.get("message")?)?;
            Some((calculate_context_tokens(usage), &branch[index + 1..]))
        })
        .unwrap_or((0, branch.as_slice()));
    let tokens = trailing
        .iter()
        .filter(|entry| entry.type_ == EntryType::Message)
        .filter_map(|entry| entry.fields.get("message"))
        .map(|message| tokenizer.count_message(&MessageParts::from_wire(message)))
        .fold(base, u64::saturating_add);
    let percent = tokens as f64 / context_window as f64 * 100.0;
    Some(json!({
        "tokens": tokens,
        "contextWindow": context_window,
        "percent": percent,
    }))
}

/// `toolCall` content blocks on one assistant message.
fn tool_call_count(message: &Value) -> u64 {
    message
        .get("content")
        .and_then(Value::as_array)
        .map_or_default(|blocks| {
            blocks
                .iter()
                .filter(|block| BlockKind::of(block) == BlockKind::ToolCall)
                .count() as u64
        })
}

// The unit battery lives in the child module (session_stats::tests); its
// use-super glob resolves through this facade's bindings and re-exports.
#[cfg(test)]
mod tests;
