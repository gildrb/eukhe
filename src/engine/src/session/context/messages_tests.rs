use super::*;

/// The retry-outcome row (SANCTIONED DIVERGENCE, operator ruling
/// 2026-09-23): one durable line per episode — the recovered and
/// exhausted texts, the structured details — and never model context.
#[test]
fn provider_retry_outcome_row_is_the_one_line_and_never_context() {
  let recovered =
    create_provider_retry_outcome_message(true, 3, "429 Too many concurrent requests");
  assert_eq!(recovered.custom_type, PROVIDER_RETRY_OUTCOME_CUSTOM_TYPE);
  let text = recovered.content.text();
  assert_eq!(text.lines().count(), 1);
  assert!(text.contains("429 Too many concurrent requests"));
  assert!(recovered.display);
  assert_eq!(
    recovered.details,
    Some(serde_json::json!({
        "success": true,
        "attempts": 3,
        "finalError": "429 Too many concurrent requests",
    }))
  );
  let exhausted = create_provider_retry_outcome_message(false, 2, "provider down");
  let text = exhausted.content.text();
  assert_eq!(text.lines().count(), 1);
  assert!(text.contains("provider down"));
  assert_eq!(
    exhausted.details,
    Some(serde_json::json!({
        "success": false,
        "attempts": 2,
        "finalError": "provider down",
    }))
  );
  // The disclosure never enters the model context.
  let converted = convert_to_llm(&[
    AgentMessage::Custom(recovered),
    AgentMessage::Custom(exhausted),
  ]);
  assert!(
    converted.is_empty(),
    "outcome row must not convert to LLM context"
  );
}

#[test]
fn model_prompt_error_row_is_never_context() {
  let message = crate::session::prompts::model_prompts::model_prompt_error_message(&[
    "/x/model-prompts.toml: bad TOML".to_string(),
  ]);
  assert_eq!(convert_to_llm(&[AgentMessage::Custom(message)]).len(), 0);
}

#[test]
fn bash_output_fences_and_status() {
  let omitted = OmittedOutput {
    bytes: 9,
    lines: 2,
    at: eukhe_types::output::OmittedAt::AfterLine(1),
  };
  let rendered = bash_output_to_text(
    "has `ticks` inside",
    Some(1),
    false,
    Some(&omitted),
    Some("/tmp/full.txt"),
  );
  assert!(rendered.contains("```\nhas `ticks` inside\n```")); // default fence
  assert!(rendered.contains("code 1"));
  assert!(rendered.contains("9 bytes (2 lines)"));
  assert!(rendered.contains("after line 1"));
  assert!(rendered.contains("/tmp/full.txt"));
  let cancelled = bash_output_to_text("x", Some(17), true, None, None);
  assert!(cancelled.contains("cancelled"));
  assert!(!cancelled.contains("17"));
  // A 3-backtick run in the output forces a 4-backtick fence.
  let fenced = bash_output_to_text("a ``` b", None, false, None, None);
  assert!(fenced.contains("````\na ``` b\n````"));
}

#[test]
fn conversion_wraps_summaries_and_drops_bookkeeping() {
  let messages = vec![
    AgentMessage::User(UserMessage {
      content: UserContent::Text("keep me".to_string()),
      timestamp: 0,
      rest: serde_json::Map::default(),
    }),
    AgentMessage::Custom(eukhe_types::session::CustomMessage {
      custom_type: SESSION_SLASH_COMMAND_CUSTOM_TYPE.to_string(),
      content: UserContent::Text("/model".to_string()),
      display: true,
      details: None,
      timestamp: 0,
      rest: serde_json::Map::default(),
    }),
    AgentMessage::Custom(eukhe_types::session::CustomMessage {
      custom_type: "arbitrary_note".to_string(),
      content: UserContent::Text("a note".to_string()),
      display: true,
      details: None,
      timestamp: 0,
      rest: serde_json::Map::default(),
    }),
    AgentMessage::BranchSummary(eukhe_types::session::BranchSummaryMessage {
      summary: "the branch".to_string(),
      from_id: "x".to_string(),
      timestamp: 0,
    }),
    AgentMessage::CompactionSummary(eukhe_types::session::CompactionSummaryMessage {
      summary: "the story".to_string(),
      tokens_before: 1,
      retained_message_count: None,
      custom_instructions: None,
      timestamp: 0,
    }),
  ];
  let converted = convert_to_llm(&messages);
  // Bookkeeping custom dropped; other custom becomes user.
  assert_eq!(converted.len(), 4);
  assert!(matches!(converted[0], AgentMessage::User(_)));
  let note = if let AgentMessage::User(user) = &converted[1] {
    user.content.text()
  } else {
    panic!("expected user")
  };
  assert_eq!(note, "a note");
  let branch = if let AgentMessage::User(user) = &converted[2] {
    user.content.text()
  } else {
    panic!("expected user")
  };
  assert!(branch.contains("[branch-summary]"));
  assert!(branch.contains("the branch"));
  let compaction = if let AgentMessage::User(user) = &converted[3] {
    user.content.text()
  } else {
    panic!("expected user")
  };
  assert!(compaction.contains("[compaction-summary]"));
  assert!(compaction.contains("the story"));
}

#[test]
fn heartbeat_prompt_message_matches_the_ts_shape() {
  let job = AgentCronJob {
    id: "job-1".to_string(),
    status: crate::orchestration::cron::JobStatus::Active,
    source: crate::orchestration::cron::JobSource::RlmHeartbeat,
    runtime_kind: None,
    delivery_mode: Some(crate::orchestration::cron::DeliveryMode::Steer),
    active_session_id: "live-1".to_string(),
    session_id: "session-1".to_string(),
    session_file: "/w/session.jsonl".to_string(),
    cwd: "/w".to_string(),
    label: Some("mission".to_string()),
    prompt: "check the mission".to_string(),
    schedule: crate::orchestration::cron::AgentCronSchedule {
      kind: crate::orchestration::cron::ScheduleKind::Interval,
      expression: "every 10m".to_string(),
      interval_ms: Some(600_000),
    },
    created_at: "2026-09-22T00:00:00.000Z".to_string(),
    updated_at: "2026-09-22T00:00:00.000Z".to_string(),
    next_run_at: Some("2026-09-22T00:10:00.000Z".to_string()),
    last_run_at: None,
    last_skipped_at: None,
    last_error: None,
    run_count: 0,
    failure_streak: 0,
  };
  let message = create_heartbeat_prompt_message(&job, 1_000);
  assert_eq!(message.custom_type, "heartbeat_prompt");
  assert!(message.display);
  assert_eq!(message.timestamp, 1_000);
  // The header sanitizes its schedule value; the prompt rides as
  // the body (TS `createHeartbeatPromptMessage`).
  assert_eq!(
    message.content,
    UserContent::Text("[heartbeat: every 10m run#0]\n\ncheck the mission".to_string())
  );
  let details = message.details.unwrap();
  assert_eq!(details["jobId"], "job-1");
  assert_eq!(details["schedule"], "every 10m");
  assert_eq!(details["status"], "active");
  assert_eq!(details["runCount"], 0);
  assert_eq!(details["nextRunAt"], "2026-09-22T00:10:00.000Z");
  // An undefined lastRunAt is omitted, not null (TS JSON.stringify
  // drops undefined fields; a first fire carries no lastRunAt).
  assert!(details.get("lastRunAt").is_none());
  // A schedule with header delimiters collapses to spaces.
  let delimited = crate::orchestration::cron::AgentCronJob {
    schedule: crate::orchestration::cron::AgentCronSchedule {
      kind: crate::orchestration::cron::ScheduleKind::Cron,
      expression: "0 0,12:every[day]".to_string(),
      interval_ms: None,
    },
    ..job.clone()
  };
  let message = create_heartbeat_prompt_message(&delimited, 2_000);
  assert!(matches!(message.content, UserContent::Text(text)
                if text.starts_with("[heartbeat: 0 0 12 every day run#0]")));
  // A repeat fire carries the previous run's lastRunAt.
  let repeat = crate::orchestration::cron::AgentCronJob {
    last_run_at: Some("2026-09-22T00:10:00.000Z".to_string()),
    run_count: 1,
    ..job
  };
  let message = create_heartbeat_prompt_message(&repeat, 2_000);
  assert!(matches!(message.content, UserContent::Text(text)
                if text.starts_with("[heartbeat: every 10m run#1]")));
  let details = message.details.unwrap();
  assert_eq!(details["runCount"], 1);
  assert_eq!(details["lastRunAt"], "2026-09-22T00:10:00.000Z");
}

#[test]
fn async_bash_completion_message_matches_the_ts_shape() {
  let bash = |pid, command: &str, exit_code| JobSettled::Bash {
    pid,
    command: command.to_owned(),
    exit_code,
    stopped_by: None,
  };
  let message = create_job_settled_message(&bash(4321, "sleep 12; echo RW_WAKE_DONE", 0), 1_000);
  assert_eq!(message.custom_type, "async_bash_completion");
  assert!(message.display);
  assert_eq!(message.timestamp, 1_000);
  let text = message.content.text();
  assert!(text.starts_with("[bash-done pid:4321 exit:0]"));
  assert!(text.ends_with("\"sleep 12; echo RW_WAKE_DONE\""));
  let details = message.details.unwrap();
  assert_eq!(details["pid"], 4321);
  assert_eq!(details["command"], "sleep 12; echo RW_WAKE_DONE");
  assert_eq!(details["exitCode"], 0);
  // A nonzero exit and embedded quotes round the same shape.
  let message = create_job_settled_message(&bash(11, "echo \"done\" && exit 2", 2), 2_000);
  assert_eq!(message.timestamp, 2_000);
  let text = message.content.text();
  assert!(text.starts_with("[bash-done pid:11 exit:2]"));
  assert!(text.ends_with(r#""echo \"done\" && exit 2""#));
  let details = message.details.unwrap();
  assert_eq!(details["exitCode"], 2);
}

#[test]
fn a_stopped_bash_completion_names_its_stopper() {
  // The agent's `srv.kill()` on its own server: the SIGTERM exit
  // carries who stopped it, in the header and the details.
  let settled = JobSettled::Bash {
    pid: 77,
    command: "python -m http.server 8774".to_owned(),
    exit_code: -15,
    stopped_by: Some(eukhe_types::job::BashStopper::Agent),
  };
  let message = create_job_settled_message(&settled, 3_000);
  let text = message.content.text();
  assert!(text.starts_with("[bash-done pid:77 exit:-15 stopped-by:agent]"));
  assert!(text.ends_with("\"python -m http.server 8774\""));
  assert_eq!(
    message.details,
    Some(serde_json::json!({
        "pid": 77,
        "command": "python -m http.server 8774",
        "exitCode": -15,
        "stoppedBy": "agent",
    }))
  );
}

#[test]
fn a_settled_bash_row_previews_a_long_command() {
  let settled = JobSettled::Bash {
    pid: 99,
    command: "echo hi\necho there\necho again\necho more".to_owned(),
    exit_code: 0,
    stopped_by: None,
  };
  let message = create_job_settled_message(&settled, 3_000);
  let text = message.content.text();
  assert!(text.starts_with("[bash-done pid:99 exit:0]"));
  assert!(text.ends_with("\"echo hi ... (+3 more lines)\""));
  assert!(!text.contains("echo there"));
  // The ledger keeps the whole script for undo, /effects and checks.
  assert_eq!(
    message
      .details
      .as_ref()
      .and_then(|d| d.get("command"))
      .cloned(),
    Some(serde_json::json!(
      "echo hi\necho there\necho again\necho more"
    ))
  );
}

#[test]
fn a_settled_cell_row_carries_its_report_and_output() {
  let settled = JobSettled::Cell {
    job: eukhe_types::job::JobId::new("cell-1").expect("id"),
    status: eukhe_types::job::CellStatus::Ok,
    output: "slept\n42".to_owned(),
  };
  let message = create_job_settled_message(&settled, 3_000);
  assert_eq!(message.custom_type, JOB_SETTLED_CUSTOM_TYPE);
  let text = message.content.text();
  assert!(text.starts_with("[job-settled job:cell-1 status:ok]"));
  assert!(text.ends_with("slept\n42"));
  assert_eq!(
    message.details,
    Some(serde_json::json!({
        "job": "cell-1",
        "status": "ok",
        "outputBytes": 8,
        "outputLines": 2,
        "outputTruncated": false,
    }))
  );
}

#[test]
fn a_long_settled_output_is_previewed_not_dumped() {
  let settled = JobSettled::Cell {
    job: eukhe_types::job::JobId::new("cell-2").expect("id"),
    status: eukhe_types::job::CellStatus::Ok,
    output: (0..40)
      .map(|turn| format!("turn {turn} output line"))
      .collect::<Vec<_>>()
      .join("\n"),
  };
  let message = create_job_settled_message(&settled, 4_000);
  let text = match &message.content {
    UserContent::Text(text) => text.clone(),
    UserContent::Blocks(_) => panic!("text content"),
  };
  assert!(text.starts_with("[job-settled job:cell-2 status:ok]"));
  assert!(text.contains("turn 0 output line"), "the head is kept");
  assert!(text.contains("turn 39 output line"), "the tail is kept");
  assert!(
    !text.contains("turn 20 output line"),
    "the middle is elided"
  );
  assert!(text.contains("earlier lines"));
  assert_eq!(
    message
      .details
      .as_ref()
      .and_then(|details| details["outputTruncated"].as_bool()),
    Some(true)
  );
}

#[test]
fn a_single_oversized_utf8_output_line_is_bounded_at_character_boundaries() {
  let output = format!(
    "{}𐐀{}𐐀{}",
    "a".repeat(599),
    "b".repeat(596),
    "c".repeat(597)
  );
  let settled = JobSettled::Cell {
    job: eukhe_types::job::JobId::new("cell-3").expect("id"),
    status: eukhe_types::job::CellStatus::Ok,
    output,
  };

  let message = create_job_settled_message(&settled, 5_000);
  let text = message.content.text();
  assert!(text.ends_with(&format!(
    "{}\n... (604 bytes omitted, 1800 bytes total)\n{}",
    "a".repeat(599),
    "c".repeat(597),
  )));
  assert_eq!(
    message.details,
    Some(serde_json::json!({
        "job": "cell-3",
        "status": "ok",
        "outputBytes": 1800,
        "outputLines": 1,
        "outputTruncated": true,
    }))
  );
}

#[test]
fn shell_output_with_a_prompt_prefix_keeps_both_edges() {
  for (prefix, suffix) in [("", ""), ("first\n", "\nlast")] {
    let output = format!("{prefix}$ {}{}{suffix}", "a".repeat(850), "b".repeat(850));
    let settled = JobSettled::Shell {
      job: eukhe_types::job::JobId::new("shell-1").expect("id"),
      status: eukhe_types::job::CellStatus::Ok,
      output,
    };
    let message = create_job_settled_message(&settled, 5_000);
    let text = message.content.text();
    assert!(text.contains(&format!("{prefix}$ {}", "a".repeat(200))));
    assert!(text.ends_with(&format!("{}{suffix}", "b".repeat(200))));
    assert!(!text.contains("aaaabbbb"));
  }
}

#[test]
fn bash_execution_becomes_user_text() {
  let bash = AgentMessage::BashExecution(eukhe_types::session::BashExecutionMessage {
    command: "cargo test".to_string(),
    output: "ok".to_string(),
    exit_code: Some(0),
    cancelled: false,
    omitted: None,
    artifact: None,
    timestamp: 0,
    exclude_from_context: None,
  });
  let converted = convert_to_llm(std::slice::from_ref(&bash));
  match &converted[0] {
    AgentMessage::User(user) => {
      assert!(user.content.text().contains("`cargo test`"));
      assert!(user.content.text().contains("```"));
    }
    _ => panic!("expected user"),
  }
  // Excluded executions drop out entirely.
  let excluded = AgentMessage::BashExecution(eukhe_types::session::BashExecutionMessage {
    exclude_from_context: Some(true),
    command: "secret".to_string(),
    output: String::new(),
    exit_code: None,
    cancelled: false,
    omitted: None,
    artifact: None,
    timestamp: 0,
  });
  assert_eq!(convert_to_llm(std::slice::from_ref(&excluded)).len(), 0);
}
