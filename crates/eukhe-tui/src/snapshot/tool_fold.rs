//! The live tool-card fold (the streamed tool-call card lifecycle: create-on-identify,
//! settle on execution start/end, the failed-frame sweep) and the assistant
//! message decode family (the ordered visible parts, the error rows, the
//! superseded-attempt ruling) - moved with their concern.
use super::{AssistantMessage, ChatEntry, MessageBlock, ToolCallCard, ToolResultView, Value};
use eukhe_types::ai::{AssistantContentBlock, StopReason};

/// Matching cards, newest invocation first. A sweep takes the newest
/// even if aborted; streamed and execution frames need a live invocation.
fn matching_cards<'a>(
    chat: &'a mut [ChatEntry],
    id: &'a str,
) -> impl Iterator<Item = (usize, &'a mut ToolCallCard)> {
    chat.iter_mut()
        .enumerate()
        .rev()
        .filter_map(move |(index, entry)| {
            let ChatEntry::Tool(card) = entry else {
                return None;
            };
            (card.id == id).then_some((index, card.as_mut()))
        })
}

fn live_card<'a>(chat: &'a mut [ChatEntry], id: &'a str) -> Option<(usize, &'a mut ToolCallCard)> {
    matching_cards(chat, id).find(|(_, card)| !card.aborted)
}

/// Fold one streamed tool call into the live transcript (TS
/// `getOrCreatePendingToolComponent` without its async deferral).
///
/// A provider announces a tool call before its function name streams in:
/// the wire `toolCall` block first arrives with an empty `name`, and later
/// `message_update` frames fill it. A card is therefore only created once
/// the call is identifiable (`id` non-empty) and named; a card created
/// earlier would carry the empty name forever (no later event corrects it),
/// fall through to the generic panel, and render the raw arguments JSON
/// instead of the tool's own card. An existing card refreshes from the
/// latest frame -- the newest streamed name and arguments win (TS builds the
/// component against the latest streaming call). A card settled by a failed
/// frame is not an existing card for this purpose: a reused id re-arms as a
/// fresh card, the way TS's empty `pendingTools` map forces a new component
/// (`resetPendingToolState` cleared it) while the old aborted component keeps
/// its sweep-written result in the transcript.
pub fn apply_streamed_tool_card(
    view: &mut crate::view::AgentView,
    id: &str,
    name: &str,
    args: &Value,
) {
    if id.is_empty() || name.is_empty() {
        return;
    }
    let name = crate::tool_card::ToolName::from(name);
    if let Some((index, card)) = live_card(&mut view.chat, id) {
        card.name = name;
        card.args = args.clone();
        view.mark_entry_stale(index);
    } else {
        view.push_entry(ChatEntry::Tool(Box::new(ToolCallCard {
            id: id.to_string(),
            name,
            args: args.clone(),
            started: false,
            ..Default::default()
        })));
    }
}

/// TS `message_end`'s failed-frame sweep: every still-pending tool card
/// settles with the failure text as an error result, and the card drops the
/// tool's late result frames (`resetPendingToolState` cleared the pending
/// map the same way -- a late `tool_execution_end` finds no component there).
pub fn settle_pending_tool_cards<S: std::hash::BuildHasher + Default>(
    view: &mut crate::view::AgentView,
    pending: &mut std::collections::HashSet<String, S>,
    aborted: &mut std::collections::HashSet<String, S>,
    text: &str,
) {
    for tool_call_id in pending.drain() {
        // Every drained id records as aborted -- late frames for a call that
        // never created a card land on nothing the same way (TS removed the
        // pending-map entry, and a late `tool_execution_start` finds no
        // component to re-create).
        aborted.insert(tool_call_id.clone());
        // The settle targets the newest card carrying the id: a re-armed
        // invocation pushed its own card, and the older settled card keeps
        // the previous sweep's result (TS's pending map only ever holds the
        // current component).
        let newest = matching_cards(&mut view.chat, &tool_call_id).next();
        if let Some((index, card)) = newest {
            card.result = Some(ToolResultView {
                content: vec![serde_json::json!({ "type": "text", "text": text })],
                details: serde_json::Value::Null,
                is_error: true,
            });
            card.result_partial = false;
            card.ended_at = Some(std::time::Instant::now());
            card.aborted = true;
            view.mark_entry_stale(index);
        }
    }
}

/// `tool_execution_start` folded into the live transcript: mark the matching
/// card running, or create it when the assistant-message frames have not
/// arrived yet. The daemon-reported tool name is authoritative -- it
/// backfills a card still carrying an empty streamed name, so the card
/// routes to its tool-specific renderer (TS creates missing components with
/// `event.toolName`). A card settled by a failed frame is not a match: a
/// reused id gets a fresh card for its new invocation, exactly like TS's
/// empty pending map.
pub fn apply_tool_execution_start(
    view: &mut crate::view::AgentView,
    tool_call_id: &str,
    tool_name: &str,
    args: Value,
) {
    if let Some((index, card)) = live_card(&mut view.chat, tool_call_id) {
        card.started = true;
        card.started_at = Some(std::time::Instant::now());
        if card.name.as_str().is_empty() && !tool_name.is_empty() {
            card.name = crate::tool_card::ToolName::from(tool_name);
        }
        if !args.is_null() {
            card.args = args;
        }
        view.mark_entry_stale(index);
        return;
    }
    view.push_entry(ChatEntry::Tool(Box::new(ToolCallCard {
        id: tool_call_id.to_string(),
        name: crate::tool_card::ToolName::from(tool_name),
        args,
        started: true,
        started_at: Some(std::time::Instant::now()),
        ..Default::default()
    })));
}

/// The failure row a failed assistant message renders (TS
/// `AssistantMessageComponent.rebuild`): an abort always shows, a provider
/// `error` only when the message carries no tool calls (their cards carry
/// the failure then). `None` for settled messages.
pub struct AssistantErrorRow {
    /// The rendered row text (provider errors carry the `Error: ` prefix).
    pub text: String,
    /// `stopReason: "aborted"` (drives the tool-call trailing spacer).
    pub aborted: bool,
}

/// The failed-attempt error row a retry supersedes (SANCTIONED DIVERGENCE
/// from TS, operator ruling 2026-09-23 -- the TS chat keeps one such row per
/// failed attempt): an error-only assistant entry, no blocks and no tool
/// calls (their cards carry the failure), not an abort. The episode's
/// `provider_retry_outcome` row replaces every superseded attempt.
#[must_use]
pub fn is_superseded_attempt_row(entry: &ChatEntry) -> bool {
    matches!(
        entry,
        ChatEntry::Assistant(assistant)
            if assistant.error.is_some()
                && !assistant.aborted
                && assistant.blocks.is_empty()
                && !assistant.has_tool_calls
    )
}

/// Both the turn outcome and the assistant row show this provider failure.
pub(super) fn provider_error(message: &eukhe_types::ai::AssistantMessage) -> &str {
    message
        .error_message
        .as_deref()
        .filter(|text| !text.is_empty())
        .unwrap_or("Unknown error")
}

/// Decode a failed assistant message's error row (TS `createErrorComponent`
/// inputs); `None` for settled messages.
#[must_use]
pub fn assistant_error_row(
    message: &eukhe_types::ai::AssistantMessage,
    tool_calls: &[(String, String, Value)],
) -> Option<AssistantErrorRow> {
    match message.stop_reason {
        StopReason::Aborted => Some(AssistantErrorRow {
            text: message
                .error_message
                .as_deref()
                .filter(|text| !text.is_empty() && *text != "Request was aborted")
                .unwrap_or("Operation aborted")
                .to_string(),
            aborted: true,
        }),
        StopReason::Error if tool_calls.is_empty() => Some(AssistantErrorRow {
            text: format!("Error: {}", provider_error(message)),
            aborted: false,
        }),
        StopReason::Error | StopReason::Stop | StopReason::Length | StopReason::ToolUse => None,
    }
}

/// Decode an assistant wire message into a message component plus tool cards.
#[must_use]
pub fn assistant_value_to_entries(message: &eukhe_types::ai::AssistantMessage) -> Vec<ChatEntry> {
    let (blocks, tool_calls) = assistant_message_parts(message);
    // TS `AssistantMessageComponent.rebuild`: an abort renders its error row
    // inside the message; a provider error renders only without tool calls
    // (their cards carry the failure). The component exists for every
    // assistant message (`message_start` creates one), so a content-less
    // failed provider attempt still folds into its own error row (TS
    // `buildConversationComponents` pushes the component unconditionally).
    let error = assistant_error_row(message, &tool_calls);
    let mut entries = Vec::new();
    if !blocks.is_empty() || error.is_some() {
        entries.push(ChatEntry::Assistant(Box::new(AssistantMessage {
            blocks,
            has_tool_calls: !tool_calls.is_empty(),
            streaming: false,
            aborted: error.as_ref().is_some_and(|row| row.aborted),
            error: error.map(|row| row.text),
        })));
    }
    for (id, name, args) in tool_calls {
        entries.push(ChatEntry::Tool(Box::new(ToolCallCard {
            id,
            name: crate::tool_card::ToolName::from(name),
            args,
            started: false,
            ..Default::default()
        })));
    }
    entries
}

/// The ordered visible blocks (thinking, text) and tool calls of one
/// assistant message.
#[must_use]
pub fn assistant_message_parts(
    message: &eukhe_types::ai::AssistantMessage,
) -> (Vec<MessageBlock>, Vec<(String, String, Value)>) {
    let mut blocks = Vec::new();
    let mut tool_calls = Vec::new();
    for block in &message.content {
        match block {
            AssistantContentBlock::Thinking(thinking) => {
                if !thinking.thinking.trim().is_empty() {
                    blocks.push(MessageBlock::Thinking(thinking.thinking.to_string()));
                }
            }
            AssistantContentBlock::Text(text) => {
                if !text.text.trim().is_empty() {
                    blocks.push(MessageBlock::Text(text.text.to_string()));
                }
            }
            AssistantContentBlock::ToolCall(call) => tool_calls.push((
                call.id.clone(),
                call.name.clone(),
                Value::Object(call.arguments.clone()),
            )),
        }
    }
    (blocks, tool_calls)
}
