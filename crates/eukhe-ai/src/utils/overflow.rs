use eukhe_bend::rules::overflow::{self as rule, Reply, Stop};
use eukhe_types::pi_ai::{AssistantMessage, StopReason};

fn stop(reason: StopReason) -> Stop {
  if matches!(reason, StopReason::Stop) {
    Stop::Stop
  } else if matches!(reason, StopReason::Length) {
    Stop::Length
  } else if matches!(reason, StopReason::Error) {
    Stop::Error
  } else {
    Stop::Other
  }
}

#[must_use]
pub fn is_context_overflow(message: &AssistantMessage, context_window: Option<u64>) -> bool {
  if super::retry::is_budget_refusal(message) {
    return false;
  }
  let error_message = if message.stop_reason == StopReason::Error {
    message.error_message.as_deref().unwrap_or_default()
  } else {
    ""
  };
  rule::is_overflow(&Reply {
    stop: stop(message.stop_reason),
    message: error_message,
    provider: message.provider.as_str(),
    window: context_window.unwrap_or(0),
    input: message.usage.input,
    cache_read: message.usage.cache_read,
    output: message.usage.output,
  })
}

#[must_use]
pub fn is_recoverable_length(message: &AssistantMessage, desired_max_output: u64) -> bool {
  rule::is_recoverable_length(
    stop(message.stop_reason),
    desired_max_output,
    message.usage.output,
  )
}
