use super::pop_superseded_attempt_row;
use crate::preferences::theme::{ColorMode, Theme};
use crate::render::view::AgentView;
use crate::transcript::chat::{ChatEntry, StatusKind};

fn view_with(entries: Vec<ChatEntry>) -> AgentView {
  let mut view = AgentView::new(Theme::builtin("forge", ColorMode::TrueColor));
  for entry in entries {
    view.push_entry(entry);
  }
  view
}

fn failed_attempt(text: &str) -> ChatEntry {
  ChatEntry::Assistant(Box::new(crate::transcript::chat::AssistantMessage {
    blocks: Vec::new(),
    has_tool_calls: false,
    streaming: false,
    error: Some(format!("Error: {text}")),
    aborted: false,
  }))
}

fn aborted_attempt() -> ChatEntry {
  ChatEntry::Assistant(Box::new(crate::transcript::chat::AssistantMessage {
    blocks: Vec::new(),
    has_tool_calls: false,
    streaming: false,
    error: Some("Operation aborted".to_string()),
    aborted: true,
  }))
}

/// The 429-storm single-line collapse (operator ruling 2026-09-23): the
/// trailing failed-attempt error row pops when its retry supersedes it --
/// and only that row (an abort, a settled reply, or a tool-carrying
/// failure stays).
#[test]
fn pops_only_the_superseded_failed_attempt() {
  let mut view = view_with(vec![
    ChatEntry::User {
      text: "hi".to_string(),
    },
    failed_attempt("429 Too many concurrent requests"),
  ]);
  assert_eq!(
    pop_superseded_attempt_row(&mut view),
    Some(failed_attempt("429 Too many concurrent requests"))
  );
  assert_eq!(view.chat_len(), 1, "only the user row remains");
  // A second pop finds nothing: exactly one row per attempt.
  assert_eq!(pop_superseded_attempt_row(&mut view), None);

  // An abort row never pops (aborts are not retried).
  let mut view = view_with(vec![aborted_attempt()]);
  assert_eq!(pop_superseded_attempt_row(&mut view), None);

  // A tool-carrying failure never pops (the cards carry the failure).
  let mut view = view_with(vec![ChatEntry::Assistant(Box::new(
    crate::transcript::chat::AssistantMessage {
      blocks: Vec::new(),
      has_tool_calls: true,
      streaming: false,
      error: Some("Error: mid-run failure".to_string()),
      aborted: false,
    },
  ))]);
  assert_eq!(pop_superseded_attempt_row(&mut view), None);

  // A status row (the episode outcome) never pops.
  let mut view = view_with(vec![ChatEntry::Status {
    text: "Recovered after 2 retries: provider down".to_string(),
    kind: StatusKind::Info,
  }]);
  assert_eq!(pop_superseded_attempt_row(&mut view), None);
}
