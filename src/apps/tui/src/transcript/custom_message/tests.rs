use super::*;
use crate::{Line, Span};
use serde_json::json;

/// Decode one `role: "custom"` wire fixture and dispatch it.
pub(super) fn decoded(message: &serde_json::Value) -> Vec<ChatEntry> {
  let mut message = message.clone();
  message["timestamp"] = json!(0);
  let message: eukhe_types::session::CustomMessage =
    serde_json::from_value(message).expect("custom fixture decodes");
  custom_message_entries(
    &CustomType::parse(&message.custom_type),
    &message.content,
    message.display,
    message.details.as_ref(),
  )
}

/// An agent's answer to the user's `@name` message decodes to the
/// `name -> you` family row.
#[test]
fn an_agent_reply_decodes_to_the_family_row() {
  let message = json!({
      "role": "custom", "customType": "agent_reply", "display": true,
      "content": "[agent-reply from alpha]\n\nI reported 42.",
      "details": { "id": "r1", "from": "alpha", "message": "I reported 42." },
  });
  assert_eq!(
    decoded(&message),
    vec![ChatEntry::Swarm(Box::new(
      crate::agents::swarm_block::SwarmRow::Reply {
        from: "alpha".to_string(),
        text: "I reported 42.".to_string(),
      }
    ))]
  );
}

#[test]
fn non_display_rows_render_nothing() {
  for custom_type in [
    "harness_digest",
    "refinement_notice",
    "eukhe.worker_recovery",
    "agent_message",
    "goal_prompt",
  ] {
    let entries = decoded(&json!({
        "role": "custom",
        "customType": custom_type,
        "content": "kept out of the transcript",
        "display": false,
        "details": { "id": "agentmsg_1", "message": "body" },
    }));
    assert!(entries.is_empty(), "{custom_type} rendered {entries:?}");
  }
}

/// The engine continuations travel as hidden custom messages and show
/// as their labelled injected rows.
#[test]
fn hidden_continuations_decode_to_labelled_rows() {
  for (custom_type, origin, kind) in [
    (
      "director_continuation",
      ContinuationOrigin::Director,
      json!({ "kind": "director" }),
    ),
    (
      "autonomous_continuation",
      ContinuationOrigin::Autonomous,
      json!({ "kind": "autonomous", "nudge": "gateFailed" }),
    ),
    (
      "quota_resume",
      ContinuationOrigin::QuotaResume,
      json!({ "kind": "quotaResume" }),
    ),
    (
      "compaction_resume",
      ContinuationOrigin::CompactionResume,
      json!({ "kind": "compactionResume" }),
    ),
  ] {
    let entries = decoded(&json!({
        "role": "custom",
        "customType": custom_type,
        "content": [{ "type": "text", "text": "Continue the task." }],
        "display": false,
        "details": { "origin": kind },
    }));
    assert_eq!(
      entries,
      vec![ChatEntry::InjectedPrompt(Box::new(InjectedPromptRow {
        kind: InjectedPromptKind::Continuation { origin },
        body: Some("Continue the task.".to_string()),
      }))],
      "{custom_type}"
    );
  }
}

#[test]
fn hidden_rule_injections_decode_to_visible_rows() {
  let content = "<system-interrupt reason=\"rule_violation\" rule=\"no-rubber-stamp\" trigger=\"rubber stamp\" where=\"text\">\nOutput interrupted.\n\nName the invariant.\n</system-interrupt>";
  let entries = decoded(&json!({
      "role": "custom",
      "customType": "ttsr-injection",
      "content": content,
      "display": false,
      "details": { "rules": ["no-rubber-stamp"], "previous": [] },
  }));
  assert_eq!(
    entries,
    vec![ChatEntry::InjectedPrompt(Box::new(InjectedPromptRow {
      kind: InjectedPromptKind::RuleInjection {
        rules: vec![RuleInjection {
          rule: "no-rubber-stamp".to_string(),
          reason: Some(RuleInjectionReason::Interrupted),
          trigger: Some("rubber stamp".to_string()),
          location: Some("text".to_string()),
          body: "Output interrupted.\n\nName the invariant.".to_string(),
        }],
      },
      body: None,
    }))]
  );
}

#[test]
fn bookkeeping_types_render_the_generic_box_when_displayed() {
  for custom_type in [
    "harness_digest",
    "refinement_notice",
    "eukhe.worker_recovery",
    "ipython_state",
    "thread_goal_state",
  ] {
    let entries = decoded(&json!({
        "role": "custom",
        "customType": custom_type,
        "content": "digest",
        "display": true,
    }));
    assert!(
      matches!(
          entries.as_slice(),
          [ChatEntry::CustomPanel(row)]
              if row.custom_type == custom_type
                  && row.content == "digest"
      ),
      "{custom_type} rendered {entries:?}"
    );
  }
}

/// A loop's end line (`eukhe.loop`, display-only) shows like the
/// director notices: the generic panel under its type label.
#[test]
fn the_loop_notice_renders_the_generic_panel() {
  let text = "Loop condition `test -f done` is now satisfied. Loop mode disabled.";
  assert_eq!(
    decoded(&json!({
        "role": "custom",
        "customType": "eukhe.loop",
        "content": text,
        "display": true,
        "details": { "end": "satisfied" },
    })),
    vec![ChatEntry::CustomPanel(Box::new(CustomPanelRow {
      custom_type: "eukhe.loop".to_string(),
      content: text.to_string(),
    }))]
  );
}

#[test]
fn agent_message_decodes_counterpart_and_body() {
  let entries = decoded(&json!({
      "role": "custom",
      "customType": "agent_message",
      "content": "[agent-message from child:model-probe]\n\nready",
      "display": true,
      "details": {
          "id": "agentmsg_1",
          "message": "ready",
          "from": {
              "sessionName": "model-probe",
              "sessionId": "sess-1",
              "activeSessionId": "aaa111",
              "runtimeKind": "subagent",
          },
          "fromRelationship": "child",
      },
  }));
  let [ChatEntry::AgentMessage(row)] = entries.as_slice() else {
    panic!("agent message row: {entries:?}");
  };
  assert_eq!(row.counterpart, "model-probe");
  assert_eq!(row.message, "ready");
}

#[test]
fn agent_message_counterpart_falls_back_to_ids() {
  let base = |from: serde_json::Value| {
    decoded(&json!({
        "role": "custom",
        "customType": "agent_message",
        "content": "[agent-message from x]\n\nhi",
        "display": true,
        "details": {
            "id": "agentmsg_2",
            "message": "hi",
            "from": from,
            "fromRelationship": "child",
        },
    }))
  };
  let entry = |entries: Vec<ChatEntry>| match entries.as_slice() {
    [ChatEntry::AgentMessage(row)] => row.counterpart.clone(),
    other => panic!("agent message row: {other:?}"),
  };
  assert_eq!(
    entry(base(
      json!({ "activeSessionId": "aaa111", "sessionId": "s1" })
    )),
    "aaa111"
  );
  assert_eq!(
    entry(base(json!({ "clientId": "client-9", "sessionId": "s1" }))),
    "client-9"
  );
  assert_eq!(entry(base(json!({ "sessionId": "s1" }))), "s1");
  assert_eq!(entry(base(json!(null))), "unknown");
  assert_eq!(
    entry(base(json!({ "sessionName": "model-probe" }))),
    "model-probe"
  );
  // Without valid id/message details the row is not an agent message;
  // it falls through to the generic box.
  let entries = decoded(&json!({
      "role": "custom",
      "customType": "agent_message",
      "content": "[agent-message from x]",
      "display": true,
      "details": { "id": 1, "message": null },
  }));
  assert!(matches!(entries.as_slice(), [ChatEntry::CustomPanel(_)]));
}

#[test]
fn injected_prompt_kinds_decode() {
  let heartbeat = decoded(&json!({
      "role": "custom",
      "customType": "heartbeat_prompt",
      "content": "[heartbeat: every 10m run#0]\n\nnudge",
      "display": true,
      "details": { "jobId": "j1", "schedule": "every 10m", "runCount": 0 },
  }));
  assert!(matches!(
      heartbeat.as_slice(),
      [ChatEntry::InjectedPrompt(boxed)]
          if matches!(boxed.kind, InjectedPromptKind::Heartbeat { ref schedule }
              if schedule.as_deref() == Some("every 10m"))
  ));
  let goal = decoded(&json!({
      "role": "custom",
      "customType": "goal_context",
      "content": "[goal: continuation]",
      "display": true,
      "details": { "kind": "continuation", "objective": "ship it" },
  }));
  assert!(matches!(
      goal.as_slice(),
      [ChatEntry::InjectedPrompt(boxed)]
          if matches!(&boxed.kind,
              InjectedPromptKind::Goal { kind, objective }
                  if kind.as_deref() == Some("continuation")
                      && objective.as_deref() == Some("ship it"))
  ));
  let restored = decoded(&json!({
      "role": "custom",
      "customType": "ipython_state_restored",
      "content": "[python-state-restored]",
      "display": true,
      "details": { "restored": false },
  }));
  assert!(matches!(
      restored.as_slice(),
      [ChatEntry::InjectedPrompt(boxed)]
          if matches!(boxed.kind, InjectedPromptKind::KernelRestored { restored: false })
  ));
  // The kernel-state row carries no expandable body.
  let restored = decoded(&json!({
      "role": "custom",
      "customType": "ipython_state_restored",
      "content": "[python-state-restored]",
      "display": true,
      "details": { "restored": true },
  }));
  assert!(matches!(
      restored.as_slice(),
      [ChatEntry::InjectedPrompt(boxed)] if boxed.body.is_none()
  ));
}

/// The RLM child status notices decode to the subagent-mail class
/// (the operator's 2026-10-01 directive: "the factory child status
/// notices should be like subagent messages not user messages"): the
/// row carries the child as its counterpart and the notice text as
/// the body, and it never renders as a turn-prompt (injected) or
/// user row -- the class assertion is the mutation pin (routing the
/// types back through the injected-prompt arm fails it).
#[test]
fn rlm_child_notice_rows_decode_to_the_agent_message_class() {
  let notices = [
    (
      "rlm_child_failure",
      "[child-failed child:lane]\n\nboom",
      json!({ "childId": "sub-1", "sessionName": "lane", "error": "boom" }),
    ),
    (
      "rlm_child_terminal_notice",
      "[child-exited: no-reply child:lane]\n\nLast assistant text: done",
      json!({ "childId": "sub-2", "sessionName": "lane", "kind": "completed_without_reply" }),
    ),
    (
      "rlm_child_terminal_notice",
      "[child-exited: cancelled child:cancel-worker]\n\nDeleted by parent",
      json!({ "childId": "sub-3", "sessionName": "cancel-worker", "kind": "cancelled", "reason": "Deleted by parent" }),
    ),
  ];
  for (custom_type, content, details) in notices {
    let entries = decoded(&json!({
        "role": "custom",
        "customType": custom_type,
        "content": content,
        "display": true,
        "details": details,
    }));
    let row = match entries.as_slice() {
      [ChatEntry::AgentMessage(row)] => row,
      other => panic!("{custom_type} must decode to the agent-message class: {other:?}"),
    };
    assert_eq!(row.direction, AgentMessageDirection::Received);
    assert_eq!(row.counterpart, details["sessionName"]);
    // The content rides intact as the body (outcome wording and
    // the child's last text included).
    assert_eq!(row.message, content);
    assert!(
      !matches!(
        entries.as_slice(),
        [ChatEntry::InjectedPrompt(_) | ChatEntry::User { .. }]
      ),
      "{custom_type} must not render as a turn-prompt/user row"
    );
  }
  // A row without details names no counterpart: the content header
  // is never parsed for one.
  let entries = decoded(&json!({
      "role": "custom",
      "customType": "rlm_child_failure",
      "content": "[child-failed child:legacy-worker]\n\nspawn failed",
      "display": true,
      "details": serde_json::Value::Null,
  }));
  assert!(matches!(
      entries.as_slice(),
      [ChatEntry::AgentMessage(row)]
          if row.counterpart == "unknown"
              && row.message == "[child-failed child:legacy-worker]\n\nspawn failed"
  ));
}

/// The unavailable-skills row decodes the failed names and keeps the
/// full report as its expandable body.
#[test]
fn python_skills_unavailable_row_decodes() {
  let unavailable = decoded(&json!({
      "role": "custom",
      "customType": "python_skills_unavailable",
      "content": "[python-skills-unavailable]\n\n- lookup: No module named 'lookup'",
      "display": true,
      "details": { "skills": ["lookup", "edit"] },
  }));
  assert!(matches!(
      unavailable.as_slice(),
      [ChatEntry::InjectedPrompt(boxed)]
          if matches!(&boxed.kind,
              InjectedPromptKind::PythonSkillsUnavailable { skills }
                  if skills == &vec!["lookup".to_string(), "edit".to_string()])
              && boxed.body.as_deref() == Some("[python-skills-unavailable]\n\n- lookup: No module named 'lookup'")
  ));
}

#[test]
fn model_prompt_error_row_is_a_warning_status_line() {
  let entries = decoded(&json!({
      "role": "custom",
      "customType": "model_prompt_error",
      "content": "[model-prompt-error]\n\nPer-model system prompt additions were not applied:\n- /x/model-prompts.toml: bad TOML",
      "display": true,
  }));
  assert!(
    matches!(
        entries.as_slice(),
        [ChatEntry::Status { text, kind: crate::transcript::chat::StatusKind::Warning }]
            if text.contains("[model-prompt-error]")
    ),
    "entries: {entries:?}"
  );
}

/// No open writes a `kernel_unavailable` row any more (the kernel's
/// absence is a notification); a session stored with one still shows
/// it where it was, as the warning status line it always was.
#[test]
fn a_stored_kernel_unavailable_row_is_a_warning_status_line() {
  let entries = decoded(&json!({
      "role": "custom",
      "customType": "kernel_unavailable",
      "content": "The Python kernel is not installed, so this session has no `python` tool; the other tools work.",
      "display": true,
  }));
  assert!(
    matches!(
        entries.as_slice(),
        [ChatEntry::Status { text, kind: crate::transcript::chat::StatusKind::Warning }]
            if text.starts_with("The Python kernel is not installed")
    ),
    "entries: {entries:?}"
  );
}

/// The row after an answer that hit the output limit and was kept as
/// it is: a warning status line with the row's text.
#[test]
fn output_limit_row_is_a_warning_status_line() {
  let text = "Response hit the elpis/qwen3.8-27b output limit (4096 tokens) and was truncated.";
  let entries = decoded(&json!({
      "role": "custom",
      "customType": "eukhe.output_limit",
      "content": text,
      "display": true,
  }));
  assert_eq!(
    entries,
    vec![ChatEntry::Status {
      text: text.to_owned(),
      kind: crate::transcript::chat::StatusKind::Warning,
    }]
  );
}
#[test]
fn shell_completion_decodes_details() {
  let entries = decoded(&json!({
      "role": "custom",
      "customType": "async_bash_completion",
      "content": "[bash-done pid:4371 exit:0]\n\nCommand: \"ls\"",
      "display": true,
      "details": { "pid": 4371, "command": "ls", "exitCode": 0 },
  }));
  assert!(matches!(
      entries.as_slice(),
      [ChatEntry::ShellCompletion(row)]
          if row.pid == Some(4371) && row.exit_code == Some(0)
  ));
  let entries = decoded(&json!({
      "role": "custom",
      "customType": "async_bash_completion",
      "content": [{ "type": "text", "text": "[bash-done]" }],
      "display": true,
      "details": { "pid": -1, "exitCode": 3 },
  }));
  assert!(matches!(
      entries.as_slice(),
      [ChatEntry::ShellCompletion(row)]
          if row.pid.is_none() && row.exit_code.is_none()
  ));
}

#[test]
fn shell_completion_decodes_its_stopper() {
  let stopped = |stopper: serde_json::Value| {
    decoded(&json!({
        "role": "custom",
        "customType": "async_bash_completion",
        "content": "[bash-done pid:12 exit:-15 stopped-by:agent]",
        "display": true,
        "details": { "pid": 12, "command": "sleep 30", "exitCode": -15, "stoppedBy": stopper },
    }))
  };
  assert_eq!(
    stopped(json!("agent")),
    vec![ChatEntry::ShellCompletion(Box::new(ShellCompletionRow {
      pid: Some(12),
      exit_code: Some(-15),
      stopped_by: Some(BashStopper::Agent),
      content: "[bash-done pid:12 exit:-15 stopped-by:agent]".to_string(),
    }))]
  );
  // An unknown stopper is an invalid details block: the default row.
  assert_eq!(
    stopped(json!("someone")),
    vec![ChatEntry::ShellCompletion(Box::new(ShellCompletionRow {
      pid: None,
      exit_code: None,
      stopped_by: None,
      content: "[bash-done pid:12 exit:-15 stopped-by:agent]".to_string(),
    }))]
  );
}

#[test]
fn agent_message_accepts_empty_string_details() {
  let entries = decoded(&json!({
      "role": "custom",
      "customType": "agent_message",
      "content": "[agent-message from x]",
      "display": true,
      "details": { "id": "", "message": "" },
  }));
  assert!(matches!(entries.as_slice(), [ChatEntry::AgentMessage(_)]));
}

#[test]
fn compaction_outcome_maps_to_status_rows() {
  let skipped = decoded(&json!({
      "role": "custom",
      "customType": "compaction_outcome",
      "content": "Compaction skipped: below threshold",
      "display": true,
      "details": { "reason": "threshold", "outcome": "skipped" },
  }));
  assert_eq!(
    skipped,
    vec![ChatEntry::Status {
      text: "Compaction skipped: below threshold".to_string(),
      kind: StatusKind::Warning,
    }]
  );
  let failed = decoded(&json!({
      "role": "custom",
      "customType": "compaction_outcome",
      "content": "Compaction failed",
      "display": true,
      "details": { "reason": "requested", "outcome": "failed" },
  }));
  assert_eq!(
    failed,
    vec![ChatEntry::Status {
      text: "Compaction failed".to_string(),
      kind: StatusKind::Error,
    }]
  );
  let malformed = decoded(&json!({
      "role": "custom",
      "customType": "compaction_outcome",
      "content": "Compaction?",
      "display": true,
      "details": { "reason": "wat" },
  }));
  assert_eq!(
    malformed,
    vec![ChatEntry::Status {
      text: "[Malformed compaction outcome message]".to_string(),
      kind: StatusKind::Error,
    }]
  );
}

#[test]
fn unknown_displayed_types_render_the_generic_box() {
  let entries = decoded(&json!({
      "role": "custom",
      "customType": "autonomous_status",
      "content": "[autonomous-status: on]",
      "display": true,
      "details": { "enabled": true },
  }));
  assert!(matches!(
      entries.as_slice(),
      [ChatEntry::CustomPanel(row)]
          if row.custom_type == "autonomous_status"
              && row.content == "[autonomous-status: on]"
  ));
}

/// Flattened rows with the trailing padding trimmed (whole-vector
/// equality against the painted transcript text).
fn plain_rows(rows: &[Line]) -> Vec<String> {
  rows
    .iter()
    .map(|row| {
      row
        .iter()
        .map(|span| span.content.as_str())
        .collect::<String>()
        .trim_end()
        .to_string()
    })
    .collect()
}

/// One gutter for every expandable chat body, the Rust twin of TS
/// #2779's `expandable-event-message.test.ts`: the dim gutter row sits
/// right below the header, the rest on the four-column indent, and the
/// collapsed rows stay bare. The compaction metadata rides its header
/// row, and the skill name lives on the header only.
#[test]
fn expandable_bodies_hang_on_one_gutter() {
  use crate::transcript::chat::Detail;
  use crate::transcript::compaction_row::render_compaction_summary;
  let theme = crate::preferences::theme::Theme::builtin(
    "forge",
    crate::preferences::theme::ColorMode::TrueColor,
  );
  let gutter = Span::styled(
    crate::transcript::branch::BRANCH_GUTTER.to_string(),
    theme.fg_style(ThemeColor::Dim),
  );
  // 57 columns wrap at the branch content width 56: one full row
  // plus one.
  let body = "w".repeat(57);
  let head = format!(
    " {}{}",
    crate::transcript::branch::BRANCH_GUTTER,
    "w".repeat(56)
  );
  let tail = format!("{}w", crate::transcript::branch::BRANCH_INDENT);
  let skill = SkillInvocationRow {
    name: "review".to_string(),
    content: body.clone(),
  };
  let goal = InjectedPromptRow {
    kind: InjectedPromptKind::Goal {
      kind: Some("continuation".to_string()),
      objective: Some("Ship.".to_string()),
    },
    body: Some(body.clone()),
  };
  let shell = ShellCompletionRow {
    pid: None,
    exit_code: Some(0),
    stopped_by: None,
    content: body.clone(),
  };
  let panel = CustomPanelRow {
    custom_type: "notice".to_string(),
    content: body.clone(),
  };
  let compacted = format!(" {body}");
  // (collapsed rows + their expected text, expanded rows, expanded
  // header text)
  let cases = vec![
    (
      Some((
        skill_invocation::render_skill_invocation(&skill, Detail::Overview, &theme, 60, false),
        vec![" [skill] review"],
      )),
      skill_invocation::render_skill_invocation(&skill, Detail::All, &theme, 60, false),
      vec![" [skill] review"],
    ),
    (
      Some((
        injected_prompt::render_injected_prompt(&goal, Detail::Overview, &theme, 60, true),
        vec!["", " Goal continuation - Ship."],
      )),
      injected_prompt::render_injected_prompt(&goal, Detail::All, &theme, 60, true),
      vec!["", " Goal continuation - Ship."],
    ),
    (
      Some((
        render::render_shell_completion(&shell, Detail::Overview, &theme, 60, false),
        vec![" ok Background shell command finished"],
      )),
      render::render_shell_completion(&shell, Detail::All, &theme, 60, false),
      vec![" ok Background shell command finished"],
    ),
    (
      None,
      render::render_custom_panel(&panel, &theme, 60),
      vec!["", " [notice]"],
    ),
    (
      Some((
        render_compaction_summary(&body, 480, None, false, &theme, 60),
        vec![" * Context compacted", compacted.as_str()],
      )),
      render_compaction_summary(&body, 480, None, true, &theme, 60),
      vec![" * Context compacted - Compacted from 480 tokens"],
    ),
  ];
  for (collapsed, expanded, header) in cases {
    if let Some((rows, text)) = collapsed {
      assert_eq!(plain_rows(&rows), text, "{rows:?}");
    }
    let mut text = header.clone();
    text.extend([head.as_str(), tail.as_str()]);
    assert_eq!(plain_rows(&expanded), text, "{expanded:?}");
    assert_eq!(expanded[header.len()][1], gutter, "{expanded:?}");
  }
}
