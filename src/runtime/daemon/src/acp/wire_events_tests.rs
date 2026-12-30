use super::*;

#[test]
fn assistant_deltas_map_to_chunks() {
  let mut state = WireMappingState::default();
  let updates = wire_updates(
    &json!({
        "type": "message_update",
        "message": { "role": "assistant" },
        "assistantMessageEvent": { "type": "thinking_delta", "delta": "think" },
    }),
    &mut state,
  );
  assert_eq!(updates.len(), 1);
  assert_eq!(
    serde_json::to_value(&updates[0]).unwrap()["sessionUpdate"],
    "agent_thought_chunk"
  );
  let updates = wire_updates(
    &json!({
        "type": "message_update",
        "message": { "role": "assistant" },
        "assistantMessageEvent": { "type": "text_delta", "delta": "answer" },
    }),
    &mut state,
  );
  assert_eq!(updates.len(), 1);
  assert_eq!(
    serde_json::to_value(&updates[0]).unwrap()["sessionUpdate"],
    "agent_message_chunk"
  );
}

/// The durable Harness throttles partial commits, so an answer may
/// arrive whole on `message_start`/`message_end`: the text no delta
/// published goes out as chunks, once, in block order.
#[test]
fn unstreamed_assistant_text_maps_to_chunks_once() {
  let mut state = WireMappingState::default();
  let chunk = |update: &AcpSessionUpdate| {
    let value = serde_json::to_value(update).unwrap();
    (
      value["sessionUpdate"].as_str().unwrap().to_owned(),
      value["content"]["text"].as_str().unwrap().to_owned(),
      value["messageId"].as_str().unwrap().to_owned(),
    )
  };
  let message = |thinking: &str, text: &str| {
    json!({
        "role": "assistant",
        "content": [
            { "type": "thinking", "thinking": thinking },
            { "type": "text", "text": text },
        ],
    })
  };
  let owned = |kind: &str, text: &str, id: &str| (kind.to_owned(), text.to_owned(), id.to_owned());
  let start = wire_updates(
    &json!({ "type": "message_start", "message": message("pl", "AC") }),
    &mut state,
  );
  assert_eq!(
    start.iter().map(chunk).collect::<Vec<_>>(),
    [
      owned("agent_thought_chunk", "pl", "eukhe-assistant-1"),
      owned("agent_message_chunk", "AC", "eukhe-assistant-1"),
    ]
  );
  let update = wire_updates(
    &json!({
        "type": "message_update",
        "message": message("pl", "ACP"),
        "assistantMessageEvent": { "type": "text_delta", "delta": "P" },
    }),
    &mut state,
  );
  assert_eq!(update.len(), 1);
  let end = wire_updates(
    &json!({ "type": "message_end", "message": message("pl", "ACP-OK") }),
    &mut state,
  );
  assert_eq!(
    end.iter().map(chunk).collect::<Vec<_>>(),
    [owned("agent_message_chunk", "-OK", "eukhe-assistant-1")]
  );
  // A fully published message adds nothing and takes no message id.
  let end = wire_updates(
    &json!({ "type": "message_end", "message": message("pl", "ACP-OK") }),
    &mut state,
  );
  assert_eq!(end.len(), 0);
  let next = wire_updates(
    &json!({ "type": "message_start", "message": message("", "B") }),
    &mut state,
  );
  assert_eq!(chunk(&next[0]).2, "eukhe-assistant-2");
}

#[test]
fn budget_update_maps_to_the_namespaced_budget_meta() {
  // The whole report rides `_meta.com.eukhe.budget`; a session
  // without a budget maps to nothing.
  let report = json!({
      "sessionId": "s1",
      "agentSessionId": "s1",
      "limits": { "tokens": 200_000, "timeMs": 600_000 },
      "free": { "costMicros": 0, "tokens": 198_500, "timeMs": 240_000, "toolCalls": 0, "requests": 0 },
      "held": { "costMicros": 0, "tokens": 0, "timeMs": 0, "toolCalls": 0, "requests": 0 },
      "spent": { "costMicros": 0, "tokens": 1_500, "timeMs": 0, "toolCalls": 0, "requests": 0 },
      "lent": { "costMicros": 0, "tokens": 0, "timeMs": 0, "toolCalls": 0, "requests": 0 },
      "over": { "costMicros": 0, "tokens": 0, "timeMs": 0, "toolCalls": 0, "requests": 0 },
      "phase": "wrap_up",
      "short": "time",
      "deadlineMs": 1_800_000_000_000_u64,
  });
  let mut state = WireMappingState::default();
  let updates: Vec<Value> = [report.clone(), Value::Null]
    .into_iter()
    .flat_map(|budget| {
      wire_updates(
        &json!({ "type": "budget_update", "budget": budget }),
        &mut state,
      )
    })
    .map(|update| serde_json::to_value(&update).unwrap())
    .collect();
  assert_eq!(
    updates,
    [json!({
        "sessionUpdate": "session_info_update",
        "_meta": { "com.eukhe": { "budget": report } },
    })]
  );
}

/// A `loop_update` publishes the whole loop status under the
/// namespaced `loop` meta.
#[test]
fn loop_update_maps_to_the_namespaced_loop_meta() {
  let mut state = WireMappingState::default();
  let status = json!({
      "phase": { "state": "judging" },
      "iteration": 2,
      "remaining": 8,
      "condition": { "command": "test -f done", "until": true },
      "prompt": "fix it",
      "failures": 0,
      "lastCheck": { "iteration": 1, "evidence": { "kind": "exited", "code": 1 } },
      "limit": { "kind": "iterations", "iterations": 10 },
      "startedAtMs": 5,
      "verdict": 1,
  });
  let updates = wire_updates(
    &json!({ "type": "loop_update", "loop": status }),
    &mut state,
  );
  let frames: Vec<Value> = updates
    .iter()
    .map(|update| serde_json::to_value(update).unwrap())
    .collect();
  assert_eq!(
    frames,
    [json!({
        "sessionUpdate": "session_info_update",
        "_meta": { "com.eukhe": { "loop": status } },
    })]
  );
}

#[test]
fn user_messages_and_lifecycle_events_map_to_nothing() {
  let mut state = WireMappingState::default();
  for event_type in [
    "message_start",
    "message_end",
    "turn_end",
    "agent_begin",
    "session_action_update",
    "auto_retry_start",
  ] {
    let updates = wire_updates(
      &json!({ "type": event_type, "message": { "role": "user" } }),
      &mut state,
    );
    assert!(updates.is_empty(), "{event_type} maps to nothing");
  }
}

#[test]
fn tool_calls_and_completions_map_like_the_ts_adapter() {
  let mut state = WireMappingState::default();
  let updates = wire_updates(
    &json!({
        "type": "tool_execution_start",
        "toolCallId": "call-1",
        "toolName": "python",
        "args": { "code": "print(1)" },
    }),
    &mut state,
  );
  let value = serde_json::to_value(&updates[0]).unwrap();
  assert_eq!(value["sessionUpdate"], "tool_call");
  assert_eq!(value["title"], "Python cell");
  assert_eq!(value["rawInput"], json!({ "code": "print(1)" }));
  let updates = wire_updates(
    &json!({
        "type": "tool_execution_end",
        "toolCallId": "call-1",
        "result": { "output": "1\n" },
        "isError": false,
    }),
    &mut state,
  );
  let value = serde_json::to_value(&updates[0]).unwrap();
  assert_eq!(value["sessionUpdate"], "tool_call_update");
  assert_eq!(value["status"], "completed");
  assert_eq!(value["content"][0]["content"]["text"], "1\n");
}

/// A shell step's call: its intent as the title, the tool's name, the
/// script also as `command`, the file it names made absolute; its
/// output streams and stays in front of the abort note.
#[test]
fn a_shell_call_streams_its_output_and_keeps_it_on_abort() {
  let mut state = WireMappingState::in_cwd("/work".into());
  let args = json!({ "i": "Listing files", "script": "ls", "path": "src" });
  let frames: Vec<Value> = [
            json!({ "type": "tool_execution_start", "toolCallId": "c1", "toolName": "bash", "args": args }),
            json!({ "type": "tool_execution_update", "toolCallId": "c1", "toolName": "bash", "args": args,
                "partialResult": { "content": [{ "type": "text", "text": "a.rs" }] } }),
            json!({ "type": "tool_execution_end", "toolCallId": "c1", "toolName": "bash",
                "result": { "content": [{ "type": "text", "text": "[error] Tool bash was aborted" }] }, "isError": true }),
        ]
        .iter()
        .flat_map(|event| wire_updates(event, &mut state))
        .map(|update| update.to_bare_value())
        .collect();
  assert_eq!(
    frames,
    [
      json!({
          "sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Listing files",
          "name": "bash", "kind": "execute", "status": "in_progress",
          "rawInput": { "i": "Listing files", "script": "ls", "path": "src", "command": "ls" },
          "locations": [{ "path": "/work/src" }],
      }),
      json!({
          "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "in_progress",
          "content": [{ "type": "content", "content": { "type": "text", "text": "a.rs" } }],
      }),
      json!({
          "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "failed",
          "content": [{ "type": "content", "content": { "type": "text",
              "text": "a.rs\n[error] Tool bash was aborted" } }],
      }),
    ]
  );
}

/// The checks are a plan: each change republishes every entry, and the
/// checks' removal empties it once. The session name is the title.
#[test]
fn checks_map_to_the_plan_and_the_name_to_the_title() {
  let mut state = WireMappingState::default();
  let acceptance = |checks: Value| {
    json!({ "type": "acceptance_update", "acceptance": {
        "label": "unverified", "state": 1, "revision": 1, "checks": checks,
        "claimed": false, "tries": 0, "maxReturns": 3,
    }})
  };
  let frames: Vec<Value> = [
    acceptance(json!([
        { "spec": { "kind": "command", "command": "cargo test" } },
        { "spec": { "kind": "command", "command": "make" }, "result": {
            "verdict": "confirmed", "at": 0, "summary": "passed", "evidence": "", "judgedAt": 1 } },
        { "spec": { "kind": "intent" }, "result": {
            "verdict": "confirmed", "at": 1, "summary": "met", "evidence": "", "judgedAt": 2 } },
    ])),
    acceptance(json!([])),
    acceptance(json!([])),
    json!({ "type": "session_info_changed", "name": "Fix the parser" }),
  ]
  .iter()
  .flat_map(|event| wire_updates(event, &mut state))
  .map(|update| update.to_bare_value())
  .collect();
  assert_eq!(
    frames,
    [
      json!({ "sessionUpdate": "plan", "entries": [
          { "content": "`cargo test` passes", "priority": "high", "status": "pending" },
          { "content": "`make` passes", "priority": "high", "status": "pending" },
          { "content": "The result meets the task's intent", "priority": "high", "status": "completed" },
      ]}),
      json!({ "sessionUpdate": "plan", "entries": [] }),
      json!({ "sessionUpdate": "session_info_update", "title": "Fix the parser" }),
    ]
  );
}

#[test]
fn compaction_end_publishes_the_meta_payload() {
  let mut state = WireMappingState::default();
  let updates = wire_updates(
    &json!({
        "type": "compaction_end",
        "result": { "tokensBefore": 4200, "summary": "a summary" },
    }),
    &mut state,
  );
  let value = serde_json::to_value(&updates[0]).unwrap();
  assert_eq!(value["sessionUpdate"], "session_info_update");
  assert_eq!(
    value["_meta"]["com.eukhe"]["compaction"],
    json!({ "tokensBefore": 4200, "summary": "a summary" })
  );
}

#[test]
fn assistant_stop_reason_is_captured_from_message_end() {
  let stop = assistant_stop(&json!({
      "type": "message_end",
      "message": { "role": "assistant", "stopReason": "length" },
  }))
  .expect("assistant message_end");
  assert_eq!(stop.stop_reason, Some(eukhe_types::ai::StopReason::Length));
  assert!(assistant_stop(&json!({
      "type": "message_end",
      "message": { "role": "user" },
  }))
  .is_none());
}

#[test]
fn empty_tool_results_carry_no_content() {
  let mut state = WireMappingState::default();
  let updates = wire_updates(
    &json!({
        "type": "tool_execution_end",
        "toolCallId": "t1",
        "result": { "output": "" },
        "isError": false,
    }),
    &mut state,
  );
  let value = serde_json::to_value(&updates[0]).unwrap();
  assert_eq!(value["sessionUpdate"], "tool_call_update");
  assert_eq!(value["status"], "completed");
  assert!(value.get("content").is_none(), "no empty content: {value}");
}

#[test]
fn empty_text_blocks_drop_out_of_the_joined_result() {
  let mut state = WireMappingState::default();
  let updates = wire_updates(
    &json!({
        "type": "tool_execution_end",
        "toolCallId": "t1",
        "result": { "content": [
            { "type": "text", "text": "" },
            { "type": "text", "text": "a" },
        ] },
        "isError": false,
    }),
    &mut state,
  );
  let value = serde_json::to_value(&updates[0]).unwrap();
  assert_eq!(value["content"][0]["content"]["text"], "a");
}

fn namespaced(update: &AcpSessionUpdate) -> Value {
  update.to_bare_value()["_meta"][super::super::meta::EUKHE_META_NAMESPACE].clone()
}

#[test]
fn rlm_child_update_maps_to_the_subagents_meta() {
  let mut state = WireMappingState::default();
  let updates = wire_updates(
    &json!({
        "type": "rlm_child_update",
        "child": {
            "id": "child-1",
            "parentId": "node-1",
            "activeSessionId": "child-live",
            "sessionName": "worker-a",
            "model": "z-ai/glm-5.3-flash",
            "label": "run the lane task",
            "status": "running",
            "durationMs": 500,
            "sessionDir": "/sessions/child-1",
        },
    }),
    &mut state,
  );
  let value = updates[0].to_bare_value();
  assert_eq!(value["sessionUpdate"], "session_info_update");
  assert_eq!(
    namespaced(&updates[0])["subagents"],
    json!([{
        "id": "child-1",
        "sessionName": "worker-a",
        "status": "running",
        "model": "z-ai/glm-5.3-flash",
    }])
  );
  let updates = wire_updates(
    &json!({
        "type": "rlm_child_update",
        "child": {
            "id": "child-2",
            "status": "cancelled",
            "error": "Deleted by parent orchestrator",
        },
    }),
    &mut state,
  );
  assert_eq!(
    namespaced(&updates[0])["subagents"],
    json!([{
        "id": "child-2",
        "status": "cancelled",
        "error": "Deleted by parent orchestrator",
    }])
  );
}

#[test]
fn refine_complete_maps_the_applied_edits_changes() {
  let mut state = WireMappingState::default();
  let updates = wire_updates(
    &json!({
        "type": "refine_complete",
        "result": {
            "id": "ref-1",
            "summary": "applied 2 edits",
            "appliedEdits": [
                { "action": "create", "kind": "memory", "id": "x", "applied": true },
                { "action": "update", "kind": "skill", "id": "y", "applied": true },
                { "action": "delete", "kind": "prompt", "id": "z", "applied": false },
            ],
        },
    }),
    &mut state,
  );
  assert_eq!(
    namespaced(&updates[0])["refinement"],
    json!({
        "status": "complete",
        "summary": "applied 2 edits",
        "changes": ["create memory:x", "update skill:y"],
    })
  );
  let updates = wire_updates(
    &json!({
        "type": "refine_complete",
        "result": { "id": "ref-2", "summary": "no edits" },
    }),
    &mut state,
  );
  assert_eq!(
    namespaced(&updates[0])["refinement"],
    json!({ "status": "complete", "summary": "no edits" })
  );
}

#[test]
fn refine_failed_maps_the_error_meta() {
  let mut state = WireMappingState::default();
  let updates = wire_updates(
    &json!({ "type": "refine_failed", "error": "Summarization failed: no responses" }),
    &mut state,
  );
  assert_eq!(
    namespaced(&updates[0])["refinement"],
    json!({ "status": "failed", "error": "Summarization failed: no responses" })
  );
}

#[test]
fn python_sent_agent_message_maps_the_target_fallback() {
  let mut state = WireMappingState::default();
  let updates = wire_updates(
    &json!({
        "type": "python_sent_agent_message",
        "toolCallId": "t7",
        "message": {
            "id": "agentmsg_1",
            "message": "Ping.",
            "deliveryStatus": "delivered",
            "target": {
                "activeSessionId": "peer-live",
                "sessionId": "peer-session",
                "sessionName": "Worker",
            },
        },
    }),
    &mut state,
  );
  assert_eq!(
    namespaced(&updates[0])["agentMessage"],
    json!({
        "toolCallId": "t7",
        "target": "Worker",
        "deliveryStatus": "delivered",
    })
  );
  let updates = wire_updates(
    &json!({
        "type": "python_sent_agent_message",
        "toolCallId": "t8",
        "message": {
            "id": "agentmsg_2",
            "message": "Ping.",
            "deliveryStatus": "queued",
            "target": {
                "activeSessionId": "peer-live",
                "sessionId": "peer-session",
            },
        },
    }),
    &mut state,
  );
  assert_eq!(
    namespaced(&updates[0])["agentMessage"],
    json!({
        "toolCallId": "t8",
        "target": "peer-session",
        "deliveryStatus": "queued",
    })
  );
}
