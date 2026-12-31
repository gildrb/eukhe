use serde_json::{json, Value};

use super::*;

const SUMMARY_PREFIX: &str =
    "The conversation history before this point was compacted into the following summary:\n\n<summary>\n";
const SUMMARY_SUFFIX: &str = "\n</summary>";

fn record(kind: &str, model: Option<Value>, data: Option<Value>) -> EntryRecord {
  let mut entry = json!({ "kind": kind, "id": 1, "conversationId": 1 });
  if let Some(model) = model {
    entry["model"] = Value::Array(vec![model]);
  }
  if let Some(data) = data {
    entry["data"] = data;
  }
  serde_json::from_value(entry).unwrap()
}

fn assistant(total: u64, stop_reason: &str) -> Value {
  json!({
      "role": "assistant", "content": [{ "type": "text", "text": "hi" }],
      "api": "faux", "provider": "faux", "model": "m",
      "usage": {
          "input": total, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": total,
          "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
      },
      "stopReason": stop_reason, "timestamp": 4,
  })
}

fn compaction(summary: &str) -> EntryRecord {
  let text = format!("{SUMMARY_PREFIX}{summary}{SUMMARY_SUFFIX}");
  record(
    "pi.compaction",
    Some(json!({ "role": "user", "content": [{ "type": "text", "text": text }], "timestamp": 9 })),
    Some(json!({
        "reason": "manual",
        "summary": { "summary": summary, "readFiles": [], "modifiedFiles": [] },
    })),
  )
}

#[test]
fn model_messages_pass_through() {
  let user = json!({ "role": "user", "content": "hello", "timestamp": 2 });
  assert_eq!(
    entry_wire_message(&record("pi.user", Some(user.clone()), None)),
    Some(user)
  );
  let result = json!({
      "role": "toolResult", "toolCallId": "c1", "toolName": "bash",
      "content": [{ "type": "text", "text": "out" }], "isError": false, "timestamp": 3,
  });
  assert_eq!(
    entry_wire_message(&record("pi.tool-result", Some(result.clone()), None)),
    Some(result)
  );
  let answer = assistant(5, "stop");
  assert_eq!(
    entry_wire_message(&record("pi.assistant", Some(answer.clone()), None)),
    Some(answer)
  );
}

#[test]
fn assistant_stop_reasons_the_tui_does_not_know_show_as_stop() {
  let mut message: AssistantMessage = serde_json::from_value(assistant(1, "deferred")).unwrap();
  let wire = |message: &AssistantMessage| {
    serde_json::to_value(assistant_wire_message(message).expect("wire message")).unwrap()
  };
  assert_eq!(wire(&message)["stopReason"], "stop");
  message.raw_stop_reason = Some("content_filter".to_owned());
  let wire = wire(&message);
  assert_eq!(wire["rawStopReason"], "content_filter");
  assert_eq!(wire["stopReasonRaw"], "content_filter");
}

#[test]
fn partial_frames_preserve_signed_blocks_across_updates() {
  let mut source = assistant(17, "pending");
  source["content"] = json!([
    { "type": "thinking", "thinking": "draft", "redacted": true, "thinkingSignature": "sig" },
    { "type": "toolCall", "id": "t1", "name": "read", "arguments": { "paths": ["a", "b"] },
      "namespace": "files", "thoughtSignature": "tool-sig" },
    { "type": "text", "text": "first", "textSignature": "final", "cacheBreakpoint": "ephemeral" }
  ]);
  let mut message: AssistantMessage = serde_json::from_value(source.clone()).unwrap();
  let first = partial_wire_message(&mut message).unwrap();
  assert_eq!(serde_json::to_value(&message).unwrap(), source);
  if let Some(AssistantContentBlock::Text(text)) = message.content.last_mut() {
    text.text = "second".into();
  }
  let second = partial_wire_message(&mut message).unwrap();
  source["stopReason"] = json!("stop");
  assert_eq!(serde_json::to_value(first).unwrap(), source);
  source["content"][2]["text"] = json!("second");
  assert_eq!(serde_json::to_value(second).unwrap(), source);
}

#[test]
fn eukhe_rows_rebuild_their_roles() {
  let bash = record(
    "eukhe.bash",
    Some(json!({ "role": "user", "content": "Ran `ls`", "timestamp": 6 })),
    Some(json!({ "command": "ls", "output": "a", "exitCode": 0, "cancelled": false })),
  );
  assert_eq!(
    entry_wire_message(&bash),
    Some(json!({
        "role": "bashExecution", "command": "ls", "output": "a", "exitCode": 0,
        "cancelled": false, "timestamp": 6,
    }))
  );
  let excluded = record(
    "eukhe.bash",
    None,
    Some(json!({ "command": "ls", "output": "", "cancelled": true,
                     "omitted": { "bytes": 4, "lines": 1, "at": "start" },
                     "artifact": "/tmp/o", "excludeFromContext": true })),
  );
  assert_eq!(
    entry_wire_message(&excluded),
    Some(json!({
        "role": "bashExecution", "command": "ls", "output": "", "cancelled": true,
        "omitted": { "bytes": 4, "lines": 1, "at": "start" },
        "artifact": "/tmp/o", "excludeFromContext": true,
        "timestamp": 0,
    }))
  );
  let branch = record(
    "eukhe.branch-summary",
    None,
    Some(json!({ "summary": "left", "fromId": "e9", "timestamp": 12 })),
  );
  assert_eq!(
    entry_wire_message(&branch),
    Some(json!({ "role": "branchSummary", "summary": "left", "fromId": "e9", "timestamp": 12 }))
  );
  let custom = record(
    "eukhe.custom",
    None,
    Some(json!({ "customType": "refinement_notice", "display": false })),
  );
  assert_eq!(
    entry_wire_message(&custom),
    Some(json!({
        "role": "custom", "customType": "refinement_notice", "content": "",
        "display": false, "timestamp": 0,
    }))
  );
}

#[test]
fn hidden_kinds_map_to_nothing() {
  let system = json!({ "role": "system", "content": "", "timestamp": 1 });
  for entry in [
    record("pi.system", Some(system), None),
    record("pi.reset", None, None),
    record(
      "eukhe.custom-state",
      None,
      Some(json!({ "customType": "x" })),
    ),
    record("app.docs", None, Some(json!({}))),
  ] {
    assert_eq!(entry_wire_message(&entry), None, "{}", entry.kind);
  }
}

#[test]
fn autoresearch_instructions_are_a_section_no_transcript_shows() {
  let goal = json!({ "role": "user", "content": "Make fib.py faster", "timestamp": 1 });
  let system = json!({
      "role": "system", "content": "", "timestamp": 2,
      "sections": {
          "autoresearch": "<autoresearch>\nAutoresearch mode is on and this branch has no experiment yet.\n</autoresearch>",
      },
  });
  let entries = [
    record("pi.user", Some(goal.clone()), None),
    record("pi.system", Some(system), None),
    record("pi.assistant", Some(assistant(9, "stop")), None),
  ];
  let messages = transcript_messages(&entries);
  assert_eq!(messages.len(), 2, "{messages:?}");
  assert_eq!(messages[0], goal);
  assert_eq!(messages[1]["role"], "assistant");
  assert!(
    !Value::Array(messages)
      .to_string()
      .contains("Autoresearch mode is on"),
    "the instructions reached a transcript"
  );
}

#[test]
fn compaction_summaries_show_the_bare_summary() {
  let entry = compaction("SUMMARY");
  assert_eq!(compaction_summary_text(&entry).unwrap(), "SUMMARY");
  assert_eq!(
    entry_wire_message(&entry),
    Some(json!({
        "role": "compactionSummary", "summary": "SUMMARY", "tokensBefore": 0, "timestamp": 9,
    }))
  );
  let imported = record(
    "eukhe.compaction-summary",
    None,
    Some(json!({ "summary": "old", "tokensBefore": 40, "timestamp": 3 })),
  );
  assert_eq!(
    entry_wire_message(&imported),
    Some(
      json!({ "role": "compactionSummary", "summary": "old", "tokensBefore": 40, "timestamp": 3 })
    )
  );
}

#[test]
fn transcript_messages_map_shown_entries_in_order() {
  let user = json!({ "role": "user", "content": "hello", "timestamp": 2 });
  let entries = [
    record("pi.user", Some(user.clone()), None),
    record("pi.reset", None, None),
    record("pi.assistant", Some(assistant(700, "stop")), None),
    compaction("S"),
  ];
  let messages = transcript_messages(&entries);
  assert_eq!(messages.len(), 3);
  assert_eq!(messages[0], user);
  assert_eq!(messages[1]["role"], "assistant");
  assert_eq!(
    messages[2],
    json!({ "role": "compactionSummary", "summary": "S", "tokensBefore": 700, "timestamp": 9 })
  );
}

#[test]
fn an_input_row_shows_in_place_of_its_user_entry() {
  let entries = [
    record(
      "eukhe.custom",
      None,
      Some(json!({
          "customType": "sideQuestion", "content": "hello", "display": true,
          "input": true,
      })),
    ),
    record(
      "pi.user",
      Some(json!({ "role": "user", "content": "hello", "timestamp": 2 })),
      None,
    ),
    record("pi.assistant", Some(assistant(1, "stop")), None),
  ];
  let messages = transcript_messages(&entries);
  assert_eq!(messages.len(), 2);
  assert_eq!(messages[0]["role"], "custom");
  assert_eq!(messages[0]["content"], "hello");
  assert_eq!(messages[1]["role"], "assistant");
}

#[test]
fn engine_inputs_show_as_hidden_custom_messages() {
  let user_entry = |text: &str, origin: Option<Value>| {
    record(
      "pi.user",
      Some(
        json!({ "role": "user", "content": [{ "type": "text", "text": text }], "timestamp": 7 }),
      ),
      origin.map(|origin| json!({ "origin": origin })),
    )
  };
  let hidden = [
    (
      json!({ "kind": "autonomous", "nudge": "continuation" }),
      "autonomous_continuation",
    ),
    (
      json!({ "kind": "autonomous", "nudge": "gateFailed" }),
      "autonomous_continuation",
    ),
    (
      json!({ "kind": "goal", "context": "continuation" }),
      "goal_prompt",
    ),
    (json!({ "kind": "director" }), "director_continuation"),
    (json!({ "kind": "quotaResume" }), "quota_resume"),
    (json!({ "kind": "compactionResume" }), "compaction_resume"),
  ];
  for (origin, custom_type) in hidden {
    let entry = user_entry(
      "[autonomous-continuation]\n\nkeep going",
      Some(origin.clone()),
    );
    assert_eq!(
      entry_wire_message(&entry),
      Some(json!({
          "role": "custom",
          "customType": custom_type,
          "content": [{ "type": "text", "text": "[autonomous-continuation]\n\nkeep going" }],
          "display": false,
          "details": { "origin": origin },
          "timestamp": 7,
      })),
    );
    let shown = entry_wire_message(&entry).expect("shown");
    let wire: AgentMessage = to_wire(&shown).expect("decodes");
    let AgentMessage::Custom(custom) = wire else {
      panic!("not a custom message: {wire:?}");
    };
    assert!(!custom.display);
  }
  for origin in [
    None,
    Some(json!({ "kind": "user" })),
    Some(json!({ "kind": "loop", "iteration": 2 })),
    Some(json!({
        "kind": "report",
        "report": { "report": "heartbeat", "schedule": "5m", "run": 1 },
    })),
  ] {
    let message = entry_wire_message(&user_entry("mine", origin.clone())).expect("shown");
    assert_eq!(message["role"], "user", "{origin:?}");
  }
  let entries = [
    user_entry("optimize the parser", None),
    record("pi.assistant", Some(assistant(1, "stop")), None),
    user_entry(
      "[autonomous-continuation]\n\nAutoresearch mode is on",
      Some(json!({ "kind": "autonomous", "nudge": "continuation" })),
    ),
    record("pi.assistant", Some(assistant(2, "stop")), None),
  ];
  let messages = transcript_messages(&entries);
  let roles: Vec<&str> = messages
    .iter()
    .map(|message| message["role"].as_str().unwrap_or_default())
    .collect();
  assert_eq!(roles, ["user", "assistant", "custom", "assistant"]);
  assert_eq!(messages[2]["display"], false);
}

#[test]
fn job_settled_report_is_a_compact_custom_row() {
  let text = "[job-settled job:workflow-70 status:ok]\n\nResume your work using the result below.\n\n{\"title\":\"long result\"}";
  let origin = serde_json::to_value(eukhe_types::input_origin::InputOrigin::Report {
    report: eukhe_types::input_origin::Report::JobSettled {
      job: eukhe_types::job::JobId::new("workflow-70").expect("job id"),
      status: eukhe_types::job::CellStatus::Ok,
    },
  })
  .expect("origin serializes");
  let entry = record(
    "pi.user",
    Some(json!({ "role": "user", "content": text, "timestamp": 7 })),
    Some(json!({ "origin": origin })),
  );
  assert_eq!(
    entry_wire_message(&entry),
    Some(json!({
        "role": "custom",
        "customType": "job_settled",
        "content": text,
        "display": true,
        "details": {
            "job": "workflow-70",
            "status": "ok",
            "origin": origin,
        },
        "timestamp": 7,
    }))
  );
}

#[test]
fn presence_matches_wire_projection_for_valid_and_malformed_entry_data() {
  let payload = "payload".repeat(8192);
  let cases = [
    (
      "eukhe.custom",
      json!({
        "customType": "agent_message", "display": false, "input": true,
        "content": [{ "type": "image", "data": payload, "mimeType": "image/png" },
          { "type": "text", "text": payload, "textSignature": "signature", "cacheBreakpoint": "ephemeral" }],
        "details": { "message": payload }, "origin": { "kind": "director" },
      }),
    ),
    (
      "eukhe.bash",
      json!({
        "command": payload, "output": payload, "exitCode": -1, "cancelled": false,
        "omitted": { "bytes": 10, "lines": 2, "at": { "afterLine": 1 } },
        "artifact": payload, "excludeFromContext": true,
      }),
    ),
    (
      "eukhe.branch-summary",
      json!({
        "summary": payload, "fromId": payload, "timestamp": 10, "fromHook": false,
        "details": { "large": payload },
      }),
    ),
    (
      "pi.compaction",
      json!({
        "reason": "manual", "summary": {
          "summary": payload, "readFiles": [payload], "modifiedFiles": [],
        },
      }),
    ),
    (
      "eukhe.compaction-summary",
      json!({ "summary": payload, "timestamp": 10 }),
    ),
  ];
  let corruptions = [
    Value::Null,
    json!(false),
    json!(7),
    json!("wrong enum"),
    json!([]),
    json!({}),
    json!([{"type": "unknown", "text": payload}]),
    json!([{"type": "image", "data": 7, "mimeType": "image/png"}]),
    json!([{"type": "text", "text": payload, "cacheBreakpoint": "unknown"}]),
  ];
  for (kind, data) in cases {
    let assert_presence = |data: Value| {
      let entry = record(kind, None, Some(data));
      assert_eq!(
        entry_has_wire_message(&entry),
        entry_wire_message(&entry).is_some(),
        "{entry:?}"
      );
      assert_eq!(
        entry_wire_timestamp(&entry),
        entry_wire_message(&entry)
          .and_then(|message| message.get("timestamp").and_then(Value::as_u64)),
        "{entry:?}"
      );
    };
    assert_presence(data.clone());
    for field in data.as_object().expect("data").keys() {
      let mut missing = data.clone();
      missing.as_object_mut().expect("data").remove(field);
      assert_presence(missing);
      for corruption in &corruptions {
        let mut malformed = data.clone();
        malformed[field] = corruption.clone();
        assert_presence(malformed);
      }
    }
    for malformed in &corruptions {
      assert_presence(malformed.clone());
    }
  }
}

#[test]
fn presence_preserves_hidden_and_wrong_role_model_rows() {
  let user = json!({ "role": "user", "content": "text", "timestamp": 5 });
  let hidden = Some(json!({ "origin": { "kind": "director" } }));
  for kind in [
    "pi.user",
    "pi.tool-result",
    "pi.assistant",
    "pi.system",
    "pi.reset",
    "app.unknown",
  ] {
    for model in [
      None,
      Some(user.clone()),
      Some(assistant(5, "stop")),
      Some(assistant(5, "pending")),
      Some(assistant(5, "deferred")),
    ] {
      for data in [None, hidden.clone(), Some(json!({ "origin": false }))] {
        let entry = record(kind, model.clone(), data);
        assert_eq!(
          entry_has_wire_message(&entry),
          entry_wire_message(&entry).is_some(),
          "{entry:?}"
        );
      }
    }
    let mut empty = record(kind, None, hidden.clone());
    empty.model = Some(Vec::new());
    assert_eq!(
      entry_has_wire_message(&empty),
      entry_wire_message(&empty).is_some()
    );
  }
}

#[test]
fn metadata_counts_match_wire_roles_and_tool_calls() {
  let mut called = assistant(5, "stop");
  called["content"] = json!([
    { "type": "text", "text": "calling" },
    { "type": "thinking", "thinking": "thought" },
    { "type": "toolCall", "id": "c1", "name": "read", "arguments": {} },
    { "type": "toolCall", "id": "c2", "name": "read", "arguments": { "text": "x".repeat(8192) } },
  ]);
  let entries = [
    record(
      "pi.user",
      Some(json!({ "role": "user", "content": "user", "timestamp": 1 })),
      None,
    ),
    record(
      "pi.user",
      Some(json!({ "role": "user", "content": "hidden", "timestamp": 2 })),
      Some(json!({ "origin": { "kind": "director" } })),
    ),
    record("pi.assistant", Some(called.clone()), None),
    record("pi.user", Some(called), None),
    record(
      "pi.tool-result",
      Some(json!({ "role": "toolResult", "toolCallId": "c1",
      "toolName": "read", "content": [], "isError": false, "timestamp": 3 })),
      None,
    ),
    record(
      "eukhe.custom",
      None,
      Some(json!({ "customType": "note", "display": false })),
    ),
    record(
      "eukhe.custom",
      None,
      Some(json!({ "customType": "bad", "display": "wrong" })),
    ),
    record(
      "pi.system",
      Some(json!({ "role": "system", "content": "system", "timestamp": 4 })),
      None,
    ),
  ];
  let expected = entries.iter().filter_map(entry_wire_message).fold(
    eukhe_core::storage::history::window::WindowStats::default(),
    |counts, row| crate::session_stats::count_row(counts, &row).0,
  );
  let actual = wire_message_counts(entries.iter());
  assert_eq!(
    serde_json::to_value(actual).expect("counts"),
    serde_json::to_value(expected).expect("reference")
  );
}
