/// The combined initial prompt for a run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InitialMessageResult {
  pub initial_message: Option<String>,
}

/// Combine stdin content, @file text, and the first CLI message into a single
/// initial prompt, mirroring `buildInitialMessage`. The first message is
/// consumed from `messages` in place.
pub fn build_initial_message(
  messages: &mut Vec<String>,
  file_text: Option<&str>,
  stdin_content: Option<&str>,
) -> InitialMessageResult {
  let message_count = messages.len().min(1);
  let parts: Vec<String> = stdin_content
    .into_iter()
    .map(str::to_owned)
    .chain(file_text.filter(|text| !text.is_empty()).map(str::to_owned))
    .chain(messages.drain(..message_count))
    .collect();
  InitialMessageResult {
    initial_message: (!parts.is_empty()).then(|| parts.join("\n\n")),
  }
}

#[cfg(test)]
#[path = "initial_message_tests.rs"]
mod tests;
