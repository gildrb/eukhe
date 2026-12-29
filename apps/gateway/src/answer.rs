use eukhe_bend::wire::{Reader, WireError, Writer};
use eukhe_bend::{decide, Entry};
use eukhe_types::ai::{AssistantContentBlock, StopReason};
use eukhe_types::daemon::SessionEvent;
use eukhe_types::session::AgentMessage;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
  Text(String),
  Failed(String),
  Stopped,
}

pub(crate) fn read_answer(reader: &mut Reader<'_>) -> Result<Option<Answer>, WireError> {
  Ok(match reader.tag_of(4, "an answer")? {
    0 => None,
    1 => Some(Answer::Text(reader.str()?.to_owned())),
    2 => Some(Answer::Failed(reader.str()?.to_owned())),
    3.. => Some(Answer::Stopped),
  })
}

pub(crate) fn write_answer(writer: &mut Writer, answer: Option<&Answer>) {
  match answer {
    None => writer.tag(0),
    Some(Answer::Text(text)) => writer.tag(1).str(text),
    Some(Answer::Failed(reason)) => writer.tag(2).str(reason),
    Some(Answer::Stopped) => writer.tag(3),
  };
}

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
          .filter_map(AssistantContentBlock::text)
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
