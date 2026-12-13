//! What a settled session event answers for the Signal peer that holds
//! the floor: the agent's text, a failure, or a stop (`crate::report`
//! decides when the peer hears it). The compiled Bend core
//! decides (`bend/gateway_answer.bend`, entry
//! `bend/ffi_gateway_answer.bend`, laws `laws/gateway_answer.bend`); this
//! file writes what the event holds and reads the answer.

use eukhe_bend::wire::{Reader, WireError, Writer};
use eukhe_bend::{decide, Entry};
use eukhe_types::ai::{AssistantContentBlock, StopReason};
use eukhe_types::daemon::SessionEvent;
use eukhe_types::session::AgentMessage;

/// One reply-worthy outcome of the bound session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    /// The agent's final text (Markdown).
    Text(String),
    /// A failed model request or turn: the reason, on one line.
    Failed(String),
    /// The turn was stopped.
    Stopped,
}

/// Both the event and report entries return this same answer type.
pub(crate) fn read_answer(reader: &mut Reader<'_>) -> Result<Option<Answer>, WireError> {
    Ok(match reader.tag_of(4, "an answer")? {
        0 => None,
        1 => Some(Answer::Text(reader.str()?.to_owned())),
        2 => Some(Answer::Failed(reader.str()?.to_owned())),
        3.. => Some(Answer::Stopped),
    })
}

/// Writes an answer as [`read_answer`] reads it: the one wire shape of
/// [`Answer`], for both entries that carry one.
pub(crate) fn write_answer(writer: &mut Writer, answer: Option<&Answer>) {
    match answer {
        None => writer.tag(0),
        Some(Answer::Text(text)) => writer.tag(1).str(text),
        Some(Answer::Failed(reason)) => writer.tag(2).str(reason),
        Some(Answer::Stopped) => writer.tag(3),
    };
}

/// The answer `event` carries: a settled assistant message's text (none
/// when it has no text), failure or stop; the error of a turn that
/// faulted without an assistant message; or, for a run that ended with no
/// assistant message at all (no model configured, a request that never
/// started), a failure that says so. A tool-use step answers nothing.
/// Every text is one the daemon sent: a model's output, far below the
/// wire's `STR_MAX`.
pub(crate) fn answer(event: &SessionEvent) -> Option<Answer> {
    decide(
        Entry::GatewayAnswer,
        |writer| match event {
            SessionEvent::AgentEnd { messages } => {
                writer.tag(0).bool(
                    messages
                        .iter()
                        .any(|message| matches!(message, AgentMessage::Assistant(_))),
                );
            }
            SessionEvent::MessageEnd {
                message: AgentMessage::Assistant(message),
            } => {
                let stop = match message.stop_reason {
                    StopReason::Stop => 0,
                    StopReason::Length => 1,
                    StopReason::Error => 2,
                    StopReason::Aborted => 3,
                    StopReason::ToolUse => 4,
                };
                let texts: Vec<&str> = message
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        AssistantContentBlock::Text(text) => Some(text.text.as_ref()),
                        AssistantContentBlock::Thinking(_) | AssistantContentBlock::ToolCall(_) => {
                            None
                        }
                    })
                    .collect();
                writer.tag(1).tag(stop).count(texts.len());
                for text in texts {
                    writer.str(text);
                }
                writer.optional(message.error_message.as_deref(), Writer::str);
            }
            SessionEvent::TurnEnd { answer, error } => {
                writer.tag(2).bool(answer.is_some());
                writer.optional(error.as_deref(), Writer::str);
            }
            SessionEvent::AgentStart
            | SessionEvent::TurnStart
            | SessionEvent::PromptProgress { .. }
            | SessionEvent::MessageStart { .. }
            | SessionEvent::MessageUpdate { .. }
            | SessionEvent::MessageEnd { .. }
            | SessionEvent::ToolExecutionStart { .. }
            | SessionEvent::ToolExecutionUpdate { .. }
            | SessionEvent::ToolExecutionEnd { .. }
            | SessionEvent::AutoRetryStart { .. }
            | SessionEvent::AutoRetryEnd { .. }
            | SessionEvent::CompactionStart { .. }
            | SessionEvent::CompactionSummaryDelta { .. }
            | SessionEvent::CompactionEnd { .. }
            | SessionEvent::SessionInfoChanged { .. }
            | SessionEvent::ServiceTierChanged { .. }
            | SessionEvent::SessionActionUpdate { .. }
            | SessionEvent::UnknownEffectsUpdate { .. }
            | SessionEvent::RanEffectsUpdate { .. }
            | SessionEvent::RunReport { .. }
            | SessionEvent::LoopUpdate { .. }
            | SessionEvent::BudgetUpdate { .. }
            | SessionEvent::PlanUsage { .. }
            | SessionEvent::CheckUpdate { .. }
            | SessionEvent::AcceptanceUpdate { .. }
            | SessionEvent::MemoryUpdate { .. }
            | SessionEvent::BashStart { .. }
            | SessionEvent::BashOutput { .. }
            | SessionEvent::BashEnd { .. }
            | SessionEvent::RefineComplete { .. }
            | SessionEvent::RefineFailed { .. }
            | SessionEvent::PythonSentAgentMessage { .. } => {
                writer.tag(3);
            }
        },
        read_answer,
    )
}

#[cfg(test)]
mod tests;
