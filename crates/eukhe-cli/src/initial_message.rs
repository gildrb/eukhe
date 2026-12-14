//! Initial message composition for non-interactive runs, ported from
//! `cli/initial-message.ts`.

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
    // The parts, in order: stdin as given, the @file text when non-empty,
    // and the first message. Presence rides on the types for both texts;
    // the message list gives at most its first element, counted once here
    // so an empty list drains nothing (drain(..1) would panic on it).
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
mod tests {
    use super::*;

    #[test]
    fn combines_parts_with_blank_lines() {
        let mut messages = vec!["hello".to_string(), "world".to_string()];
        let result = build_initial_message(&mut messages, Some("file text"), Some("stdin text"));
        assert_eq!(
            result.initial_message.as_deref(),
            Some("stdin text\n\nfile text\n\nhello")
        );
        assert_eq!(messages, vec!["world"]);
    }

    #[test]
    fn empty_when_nothing_given() {
        let mut messages: Vec<String> = vec![];
        let result = build_initial_message(&mut messages, None, None);
        assert_eq!(result.initial_message, None);
    }
}
