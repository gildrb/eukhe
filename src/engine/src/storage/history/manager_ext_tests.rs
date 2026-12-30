use crate::storage::history::manager::SessionManager;
use eukhe_types::pi_ai::Api;
use eukhe_types::session::AgentMessage;

fn assistant() -> AgentMessage {
  AgentMessage::Assistant(eukhe_types::ai::AssistantMessage {
    content: vec![],
    api: Api::parse("openai-completions"),
    provider: "openai".to_string(),
    model: "m".into(),
    response_model: None,
    response_id: None,
    diagnostics: None,
    usage: eukhe_types::ai::Usage::default(),
    stop_reason: eukhe_types::ai::StopReason::Stop,
    stop_reason_raw: None,
    error_message: None,
    timestamp: 0,
    timing: None,
    rest: serde_json::Map::default(),
  })
}

fn user(text: &str) -> AgentMessage {
  AgentMessage::User(eukhe_types::ai::UserMessage {
    content: eukhe_types::ai::UserContent::Text(text.to_string()),
    timestamp: 0,
    rest: serde_json::Map::default(),
  })
}

#[test]
fn branch_and_summary() {
  let tmp = tempfile::tempdir().unwrap();
  let mut manager = SessionManager::in_memory(tmp.path());
  let a = manager.append_message(user("first"));
  let b = manager.append_message(assistant());
  assert_eq!(manager.get_branch(None).len(), 2);
  // Branch from a: the path is just [a].
  manager.branch(&a);
  assert_eq!(manager.get_branch(None).len(), 1);
  // Append after branching creates a sibling of b.
  let summary_id = manager.branch_with_summary(Some(&a), "went back", None, None, None);
  assert!(manager.get_entry_by_id(&summary_id).is_some());
  // b still exists (sibling branch).
  assert!(manager.get_entry_by_id(&b).is_some());
}

#[test]
fn user_content_detection() {
  let tmp = tempfile::tempdir().unwrap();
  let mut manager = SessionManager::in_memory(tmp.path());
  // Creation prefix only: no user content.
  manager.append_model_change("openai", "m");
  manager.append_thinking_level_change("medium");
  assert!(!manager.has_user_content());
  manager.append_message(user("real content"));
  assert!(manager.has_user_content());
}

#[test]
fn labels_on_active_branch() {
  let tmp = tempfile::tempdir().unwrap();
  let mut manager = SessionManager::in_memory(tmp.path());
  let a = manager.append_message(user("first"));
  let label_entry = manager.append_label_change(&a, Some("checkpoint"));
  assert!(manager.get_entry_by_id(&label_entry).is_some());
  assert_eq!(manager.get_label(&a).as_deref(), Some("checkpoint"));
  // Clear the label.
  manager.append_label_change(&a, None);
  assert_eq!(manager.get_label(&a), None);
}
