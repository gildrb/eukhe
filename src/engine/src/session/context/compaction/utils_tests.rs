use super::*;
use eukhe_types::pi_ai::{Api, KnownApi};

fn user(text: &str) -> AgentMessage {
  AgentMessage::User(eukhe_types::ai::UserMessage {
    content: eukhe_types::ai::UserContent::Text(text.to_string()),
    timestamp: 0,
    rest: serde_json::Map::default(),
  })
}

fn assistant_with_tool_call() -> AgentMessage {
  let mut arguments = serde_json::Map::new();
  arguments.insert(
    "input".to_string(),
    serde_json::json!("[/src/main.rs#1A2B]\nPUT 1.=1:\n+fn main() {}"),
  );
  AgentMessage::Assistant(eukhe_types::ai::AssistantMessage {
    content: vec![
      eukhe_types::ai::AssistantContentBlock::Text(eukhe_types::ai::TextContent {
        text: "doing it".into(),
        text_signature: None,
        rest: serde_json::Map::default(),
        cache_breakpoint: None,
      }),
      eukhe_types::ai::AssistantContentBlock::ToolCall(eukhe_types::ai::ToolCall {
        id: "tc1".to_string(),
        name: "edit".to_string(),
        arguments,
        thought_signature: None,
        rest: serde_json::Map::default(),
      }),
    ],
    api: Api::Known(KnownApi::OpenAICompletions),
    provider: "p".to_string(),
    model: "m".into(),
    response_model: None,
    response_id: None,
    diagnostics: None,
    usage: eukhe_types::ai::Usage::default(),
    stop_reason: eukhe_types::ai::StopReason::ToolUse,
    stop_reason_raw: None,
    error_message: None,
    timestamp: 0,
    timing: None,
    rest: serde_json::Map::default(),
  })
}

#[test]
fn file_ops_from_edit_tool_call() {
  let mut ops = FileOperations::default();
  let message = assistant_with_tool_call();
  extract_file_ops_from_message(&message, &mut ops);
  assert!(ops.edited.contains("/src/main.rs"));
  let (read, modified) = compute_file_lists(&ops);
  assert_eq!(read.len(), 0);
  assert_eq!(modified, vec!["/src/main.rs".to_string()]);
  assert!(format_file_operations(&read, &modified).contains("<modified-files>"));
}

#[test]
fn serialization_format() {
  let messages = vec![user("do the thing"), assistant_with_tool_call()];
  let text = serialize_conversation(&messages);
  assert!(text.starts_with("[User]: do the thing"));
  assert!(text.contains("[Assistant]: doing it"));
  assert!(text.contains("[Assistant tool calls]: #1 edit(input="));
}

/// Thinking stays out of the summarizer's transcript: replayed thinking
/// could make the request larger than the context it summarizes.
#[test]
fn serialization_omits_thinking() {
  let mut message = assistant_with_tool_call();
  let AgentMessage::Assistant(assistant) = &mut message else {
    unreachable!("assistant_with_tool_call builds an assistant message");
  };
  assistant.content.insert(
    0,
    serde_json::from_value(serde_json::json!({"type": "thinking", "thinking": "secret"}))
      .expect("thinking block decodes"),
  );
  assert_eq!(
    serialize_conversation(&[message]),
    serialize_conversation(&[assistant_with_tool_call()])
  );
}

fn tool_result(text: &str, tool_name: &str, is_error: bool, tool_call_id: &str) -> AgentMessage {
  AgentMessage::ToolResult(eukhe_types::ai::ToolResultMessage {
    tool_call_id: tool_call_id.to_string(),
    tool_name: tool_name.to_string(),
    content: vec![eukhe_types::ai::UserContentBlock::Text(
      eukhe_types::ai::TextContent {
        text: text.into(),
        text_signature: None,
        rest: serde_json::Map::default(),
        cache_breakpoint: None,
      },
    )],
    details: None,
    is_error,
    timestamp: 0,
    rest: serde_json::Map::default(),
  })
}

fn assistant_with_tool_calls(calls: &[(&str, &str, &str)]) -> AgentMessage {
  AgentMessage::Assistant(eukhe_types::ai::AssistantMessage {
    content: calls
      .iter()
      .map(|(id, name, code)| {
        let mut arguments = serde_json::Map::new();
        arguments.insert("code".to_string(), serde_json::json!(code));
        eukhe_types::ai::AssistantContentBlock::ToolCall(eukhe_types::ai::ToolCall {
          id: id.to_string(),
          name: name.to_string(),
          arguments,
          thought_signature: None,
          rest: serde_json::Map::default(),
        })
      })
      .collect(),
    api: Api::Known(KnownApi::OpenAICompletions),
    provider: "p".to_string(),
    model: "m".into(),
    response_model: None,
    response_id: None,
    diagnostics: None,
    usage: eukhe_types::ai::Usage::default(),
    stop_reason: eukhe_types::ai::StopReason::ToolUse,
    stop_reason_raw: None,
    error_message: None,
    timestamp: 0,
    timing: None,
    rest: serde_json::Map::default(),
  })
}

/// Short success results label with the tool name (TS #2424:
/// `[Tool result (bash)]`), and error results mark the failure
/// (`[Tool result (edit, error)]`).
#[test]
fn tool_result_labels_carry_the_tool_name_and_error_marker() {
  assert_eq!(
    serialize_conversation(std::slice::from_ref(&tool_result(
      "the output",
      "bash",
      false,
      "tc1"
    ))),
    "[Tool result (bash)]: the output"
  );
  assert_eq!(
    serialize_conversation(std::slice::from_ref(&tool_result(
      "the failure",
      "edit",
      true,
      "tc1"
    ))),
    "[Tool result (edit, error)]: the failure"
  );
}

/// Repeated calls of the same tool pair with their results through the
/// sequential `#N` index on both the call and the result label, so the
/// summarizer can match each result to its call by position (TS
/// #2424's pairing fix).
#[test]
fn repeated_same_tool_calls_pair_by_index() {
  let messages = vec![
    assistant_with_tool_calls(&[("c1", "python", "a"), ("c2", "python", "b")]),
    tool_result("first output", "python", false, "c1"),
    tool_result("second output", "python", true, "c2"),
  ];
  let expected = [
    "[Assistant tool calls]: #1 python(code=\"a\"); #2 python(code=\"b\")",
    "[Tool result (python) #1]: first output",
    "[Tool result (python, error) #2]: second output",
  ]
  .join("\n\n");
  assert_eq!(serialize_conversation(&messages), expected);
}

/// A result whose call was not serialized (a partial message list)
/// falls back to the name-only label (TS #2424's
/// orphan arm).
#[test]
fn orphan_tool_result_falls_back_to_the_name_only_label() {
  let messages = vec![
    assistant_with_tool_calls(&[("c1", "bash", "ls")]),
    tool_result("orphan output", "python", false, "tc-orphan"),
  ];
  let expected = [
    "[Assistant tool calls]: #1 bash(code=\"ls\")",
    "[Tool result (python)]: orphan output",
  ]
  .join("\n\n");
  assert_eq!(serialize_conversation(&messages), expected);
}

/// The combined character cap (TS #2385): the two file blocks may add
/// at most 6000 characters to a summary. Read-only entries are the
/// least valuable and drop first, from the alphabetical end; modified
/// entries drop only after the read-only list is empty.
#[test]
fn file_lists_cap_combined_chars_dropping_read_only_first() {
  // 37-char entries: each contributes 38 chars, so the cap keeps
  // 157 (157*38 = 5966; 158*38 = 6004).
  let long: Vec<String> = (0..250).map(|i| format!("read-{i:032}")).collect();
  let file_ops = FileOperations {
    read: long.iter().cloned().collect(),
    ..Default::default()
  };
  let (read_files, modified_files) = compute_file_lists(&file_ops);
  assert_eq!(read_files, long[..157].to_vec());
  assert!(file_list_chars(&read_files, &modified_files) <= FILE_LIST_MAX_COMBINED_CHARS);

  // Read-only entries still present: modified entries never shed,
  // even over the combined budget.
  let file_ops = FileOperations {
    read: long.iter().cloned().collect(),
    edited: BTreeSet::from(["modified.rs".to_string()]),
    ..Default::default()
  };
  let (read_files, modified_files) = compute_file_lists(&file_ops);
  assert_eq!(read_files, long[..157].to_vec());
  assert_eq!(modified_files, vec!["modified.rs".to_string()]);

  let modified_all: Vec<String> = (0..250).map(|i| format!("mod-{i:032}")).collect();
  let mut file_ops = FileOperations {
    edited: modified_all.iter().cloned().collect(),
    ..Default::default()
  };
  let (read_files, modified_files) = compute_file_lists(&file_ops);
  assert_eq!(read_files.len(), 0);
  assert_eq!(modified_files, modified_all[..162].to_vec());

  // A shorter read-only path cannot backfill the six characters
  // left when a modified path had to be dropped.
  file_ops.read.insert("a.rs".to_string());
  assert_eq!(compute_file_lists(&file_ops), (read_files, modified_files));

  // Under the cap nothing drops.
  let file_ops = FileOperations {
    read: BTreeSet::from(["a.rs".to_string()]),
    ..Default::default()
  };
  let (read_files, modified_files) = compute_file_lists(&file_ops);
  assert_eq!(read_files, vec!["a.rs".to_string()]);
  assert_eq!(modified_files.len(), 0);
}

/// The stored summary's file blocks strip before the update prompt (TS
/// #2385 `stripFileListBlocks`): end blocks, mid-summary blocks, and
/// blocks-only summaries; an open tag without its close never matched
/// the TS regex, so it stays.
#[test]
fn strip_file_list_blocks_removes_read_and_modified_blocks() {
  // Blocks riding the end of a stored summary.
  assert_eq!(
            strip_file_list_blocks(
                "the summary\n\n<read-files>\na.rs\nb.rs\n</read-files>\n\n<modified-files>\nc.rs\n</modified-files>"
            ),
            "the summary"
        );
  // Blocks mid-summary (hook- or handwritten summaries).
  assert_eq!(
    strip_file_list_blocks("before\n\n<modified-files>m.rs</modified-files>\n\nafter"),
    "before\n\nafter"
  );
  // A summary that contained only file blocks leaves nothing.
  assert_eq!(
    strip_file_list_blocks(
      "<read-files>\na.rs\n</read-files>\n\n<modified-files>\nb.rs\n</modified-files>"
    ),
    ""
  );
  // No blocks: unchanged except the trailing trim (TS `.trimEnd()`).
  assert_eq!(strip_file_list_blocks("plain summary\n\n"), "plain summary");
  // An open tag without its close stays.
  assert_eq!(
    strip_file_list_blocks("a <read-files> b"),
    "a <read-files> b"
  );
  assert_eq!(
    strip_file_list_blocks(
      "alpha\n\n<read-files> unclosed\n\n<modified-files>\na.txt\n</modified-files>\nend"
    ),
    "alpha\n\n<read-files> unclosed\nend"
  );
  // The outer close makes one block either way: the regex's lazy
  // span swallows the inner complete block with the outer tag.
  assert_eq!(
    strip_file_list_blocks(
      "<read-files> x <modified-files>a</modified-files> y </read-files> tail"
    ),
    " tail"
  );
}

#[test]
fn tool_result_truncated() {
  let long = "x".repeat(10_000);
  let result = AgentMessage::ToolResult(eukhe_types::ai::ToolResultMessage {
    tool_call_id: "c".to_string(),
    tool_name: "bash".to_string(),
    content: vec![eukhe_types::ai::UserContentBlock::Text(
      eukhe_types::ai::TextContent {
        text: long.into(),
        text_signature: None,
        rest: serde_json::Map::default(),
        cache_breakpoint: None,
      },
    )],
    details: None,
    is_error: false,
    timestamp: 0,
    rest: serde_json::Map::default(),
  });
  let text = serialize_conversation(std::slice::from_ref(&result));
  assert!(text.contains("characters truncated; first"));
  assert!(text.contains("last 500 kept"));
  // The serialized result stays within the budget (plus markers).
  assert!(text.chars().count() < TOOL_RESULT_MAX_CHARS + 200);
}
