use super::*;
use eukhe_types::session::EntryBase;

fn entry(id: &str, parent: Option<&str>, message: AgentMessage) -> FileEntry {
  FileEntry::Message {
    message,
    base: EntryBase {
      id: Some(id.to_string()),
      parent_id: parent.map(str::to_owned),
      timestamp: Some("2024-01-01T00:00:00.000Z".to_string()),
      rest: serde_json::Map::default(),
    },
  }
}

fn user(text: &str) -> AgentMessage {
  AgentMessage::User(eukhe_types::ai::UserMessage {
    content: eukhe_types::ai::UserContent::Text(text.to_string()),
    timestamp: 0,
    rest: serde_json::Map::default(),
  })
}

#[test]
fn collects_old_branch_to_common_ancestor() {
  // root -> u1 -> a1 -> u2 (old leaf)
  //        \\-> u3 (target, sibling of a1's subtree? no: sibling of u1's children)
  let entries = vec![
    entry("u1", None, user("start")),
    entry("a1", Some("u1"), user("assistant turn")),
    entry("u2", Some("a1"), user("old leaf")),
    entry("u3", Some("u1"), user("target")),
  ];
  let result = collect_entries_for_branch_summary(&entries, Some("u2"), "u3");
  assert_eq!(result.common_ancestor_id.as_deref(), Some("u1"));
  // u2 and a1 are collected (target ancestor excluded).
  assert_eq!(result.entries.len(), 2);
  assert_eq!(result.entries[0].id(), Some("a1"));
  assert_eq!(result.entries[1].id(), Some("u2"));
}

#[test]
fn preparation_respects_budget_and_keeps_boundaries() {
  let tokenizer = Tokenizer::unknown_model();
  let mut entries = Vec::new();
  for i in 0..10 {
    entries.push(entry(
      &format!("e{i}"),
      None,
      user(&format!("{i}{}", " the".repeat(6))),
    ));
  }
  let preparation = prepare_branch_entries(&tokenizer, &entries, 7);
  assert_eq!(preparation.messages.len(), 1);
  let tight = prepare_branch_entries(&tokenizer, &entries, 6);
  assert_eq!(tight.messages.len(), 0);
  let unlimited = prepare_branch_entries(&tokenizer, &entries, 0);
  assert_eq!(unlimited.messages.len(), 10);
}

#[test]
fn request_and_finalize() {
  let entries = vec![entry("e0", None, user("explore the widget"))];
  let (messages, preparation) = build_branch_summary_request(
    &Tokenizer::unknown_model(),
    &entries,
    0,
    Some("focus on x"),
    false,
  );
  assert_eq!(messages.len(), 1);
  match &messages[0] {
    AgentMessage::User(user) => {
      let text = user.content.text();
      assert!(text.starts_with("<conversation>"));
      assert!(text.contains("Additional focus: focus on x"));
    }
    _ => panic!("expected user"),
  }
  let result = finalize_branch_summary("## Goal\nexplore", &preparation);
  let summary = result.summary.unwrap();
  assert!(summary.contains("The user explored a different conversation branch"));
  assert!(summary.contains("## Goal"));
  // Presentation wraps in the branch envelope.
  assert!(branch_summary_presentation("s").contains("[branch-summary]"));
}

#[test]
fn compaction_entries_become_summary_messages() {
  let compaction = FileEntry::Compaction {
    payload: eukhe_types::session::CompactionEntry {
      summary: "prior state".to_string(),
      first_kept_entry_id: "x".to_string(),
      tokens_before: 10,
      details: None,
      from_hook: None,
      custom_instructions: None,
      usage: None,
    },
    base: EntryBase {
      id: Some("c0".to_string()),
      parent_id: None,
      timestamp: Some("2024-01-01T00:00:00.000Z".to_string()),
      rest: serde_json::Map::default(),
    },
  };
  let message = get_message_from_entry(&compaction).unwrap();
  match message {
    AgentMessage::CompactionSummary(summary) => {
      assert_eq!(summary.summary, "prior state");
      assert_eq!(summary.tokens_before, 10);
    }
    _ => panic!("expected compaction summary"),
  }
}

/// The window count mirrors the summary call's slicing and prompt
/// exactly (TS #2411's `estimateBranchSummaryRequestTokens`).
#[test]
fn branch_window_count_shapes() {
  let tokenizer = Tokenizer::unknown_model();
  let big = vec![entry("e0", None, user(&" the".repeat(10_000)))];
  assert_eq!(
    branch_summary_request_tokens(
      &tokenizer,
      &big,
      20_000,
      DEFAULT_BRANCH_RESERVE_TOKENS,
      None,
      false
    ),
    DEFAULT_BRANCH_RESERVE_TOKENS + 1
  );
  let entries = vec![entry("e0", None, user("explore the widget"))];
  let big_reserve = branch_summary_request_tokens(
    &tokenizer,
    &entries,
    200_000,
    DEFAULT_BRANCH_RESERVE_TOKENS,
    Some("focus on x"),
    false,
  );
  let small_reserve = branch_summary_request_tokens(
    &tokenizer,
    &entries,
    200_000,
    100,
    Some("focus on x"),
    false,
  );
  assert!(big_reserve > small_reserve);
  // A window that slices entries away (60,000 tokens each) shrinks
  // the request the model must hold, so the count shrinks with it.
  let wide = vec![
    entry("e0", None, user(&" the".repeat(60_000))),
    entry("e1", Some("e0"), user(&" the".repeat(60_000))),
    entry("e2", Some("e1"), user(&" the".repeat(60_000))),
  ];
  let big_window = branch_summary_request_tokens(&tokenizer, &wide, 200_000, 16_384, None, false);
  let small_window = branch_summary_request_tokens(&tokenizer, &wide, 100_000, 16_384, None, false);
  assert!(big_window > small_window);
}
