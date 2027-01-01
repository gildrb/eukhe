#![allow(
  clippy::large_futures,
  clippy::too_many_lines,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]

#[path = "support/eukhe.rs"]
mod eukhe;
use eukhe::eukhe_command;

#[path = "support/durable_store.rs"]
mod durable_store;

use durable_store::{read_transcript, session_dirs, storage_contains};

fn run(args: &[&str], script: &serde_json::Value) -> (String, String, i32) {
  let home = tempfile::TempDir::new().unwrap();
  let output = eukhe_command()
    .args(args)
    .env("HOME", home.path())
    .env("EUKHE_AGENT_DIR", home.path().join("agent"))
    .env("EUKHE_FAUX_SCRIPT", script.to_string())
    .env_remove("RLM_DEPTH")
    .current_dir(home.path())
    .output()
    .expect("binary present");
  (
    String::from_utf8_lossy(&output.stdout).to_string(),
    String::from_utf8_lossy(&output.stderr).to_string(),
    output.status.code().unwrap_or(-1),
  )
}

#[test]
fn print_mode_text_output_matches_the_scripted_response() {
  let script = serde_json::json!({ "responses": ["first answer"] });
  let (stdout, stderr, code) = run(&["-p", "say something"], &script);
  assert_eq!(code, 0, "stderr: {stderr}");
  assert_eq!(stdout, "first answer\n");
  assert_eq!(stderr, "");
}

fn traced_script() -> serde_json::Value {
  serde_json::json!({ "reasoning": true, "responses": [
        { "content": [
            { "type": "thinking", "thinking": "The user wants the greeting fixed. First read hello.rs to see what it prints.\n\nThen run the check." },
            { "type": "text", "text": "Reading the file, then running the check." },
            { "type": "toolCall", "name": "read", "arguments": { "path": "hello.rs" }, "id": "call-read" },
            { "type": "toolCall", "name": "bash", "arguments": { "script": "cat missing.txt" }, "id": "call-bash" },
        ] },
        { "content": [
            { "type": "thinking", "thinking": "The read worked and the check failed. Report both." },
            { "type": "text", "text": "The greeting in hello.rs prints Helo world." },
        ] },
    ] })
}

#[test]
fn print_mode_piped_stderr_stays_empty_through_thinking_and_tools() {
  let home = isolated_home();
  std::fs::write(home.path().join("hello.rs"), "fn greet() {}\n").unwrap();
  let (stdout, stderr, code) = run_in_home(home.path(), &["-p", "fix it"], &traced_script());
  assert_eq!(code, 0, "stderr: {stderr}");
  assert_eq!(stdout, "The greeting in hello.rs prints Helo world.\n");
  assert!(stderr.is_empty(), "{stderr}");
}

#[test]
fn print_mode_traces_progress_on_a_terminal_stderr() {
  use std::io::Read;
  use std::process::Stdio;

  let home = isolated_home();
  std::fs::write(home.path().join("hello.rs"), "fn greet() {}\n").unwrap();
  let pty = nix::pty::openpty(None, None).expect("open pty");
  let child = command_in_home(home.path(), &["-p", "fix it"], &traced_script())
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::from(pty.slave))
    .spawn()
    .expect("binary present");
  let output = child.wait_with_output().expect("the run ends");
  let mut master = std::fs::File::from(pty.master);
  nix::fcntl::fcntl(
    std::os::fd::AsRawFd::as_raw_fd(&master),
    nix::fcntl::FcntlArg::F_SETFL(nix::fcntl::OFlag::O_NONBLOCK),
  )
  .expect("non-blocking master");
  let mut trace = Vec::new();
  let mut chunk = [0u8; 4096];
  while let Ok(read @ 1..) = master.read(&mut chunk) {
    trace.extend_from_slice(&chunk[..read]);
  }
  let trace = String::from_utf8_lossy(&trace).replace("\r\n", "\n");
  assert_eq!(output.status.code(), Some(0), "{trace}");
  assert_eq!(
    String::from_utf8_lossy(&output.stdout),
    "The greeting in hello.rs prints Helo world.\n"
  );
  let lines: Vec<&str> = trace.lines().collect();
  let position = |needle: &str| {
    lines
      .iter()
      .position(|line| line.trim_start().starts_with(needle))
      .unwrap_or_else(|| panic!("no {needle:?} line in {trace}"))
  };
  let order = [
    position("+ thinking: The user wants the greeting fixed."),
    position("ok read"),
    position("x  bash"),
    position("+ thinking: The read worked and the check failed."),
    position("-- "),
  ];
  assert!(order.is_sorted(), "{order:?} in {trace}");
  assert!(lines[order[4]].contains(" 2 tools, 1 failed - "), "{trace}");
  assert!(trace.is_ascii(), "{trace}");
}

#[test]
fn print_mode_multi_prompt_consumes_responses_in_order() {
  let script = serde_json::json!({ "responses": ["first answer", "second answer"] });
  let (stdout, _, code) = run(&["-p", "one", "two"], &script);
  assert_eq!(code, 0);
  assert_eq!(stdout, "second answer\n");
}

#[test]
fn print_mode_json_streams_ts_shaped_events() {
  let script = serde_json::json!({ "responses": ["json answer"] });
  let (stdout, stderr, code) = run(&["--mode", "json", "-p", "hi"], &script);
  assert_eq!(code, 0, "stderr: {stderr}");
  let lines: Vec<serde_json::Value> = stdout
    .lines()
    .map(serde_json::from_str)
    .collect::<Result<_, _>>()
    .unwrap();
  assert_eq!(lines[0]["type"], "session");
  assert_eq!(lines[0]["version"], 3);
  assert!(lines[0]["timestamp"].is_string());
  assert_eq!(lines[0]["rlmDepth"], 0);
  let types: Vec<&str> = lines
    .iter()
    .map(|line| line["type"].as_str().unwrap_or_default())
    .collect();
  assert_eq!(types[1], "agent_start");
  assert!(types.contains(&"turn_start"));
  assert!(types.contains(&"message_start"));
  assert!(types.contains(&"message_end"));
  assert!(types.contains(&"turn_end"));
  let user = lines
    .iter()
    .find(|line| line["type"] == "message_start" && line["message"]["role"] == "user")
    .unwrap();
  assert_eq!(user["message"]["content"][0]["text"], "hi");
  let assistant = lines
    .iter()
    .find(|line| line["type"] == "message_end" && line["message"]["role"] == "assistant")
    .unwrap();
  assert_eq!(assistant["message"]["content"][0]["text"], "json answer");
  assert_eq!(assistant["message"]["stopReason"], "stop");
  assert_eq!(*types.last().unwrap(), "agent_end");
}

#[test]
fn print_mode_no_discovery_flags_stop_skill_and_template_expansion() {
  let home = isolated_home();
  let agent = home.path().join(".eukhe");
  std::fs::create_dir_all(agent.join("skills/agent-skill")).unwrap();
  std::fs::write(
    agent.join("skills/agent-skill/SKILL.md"),
    "---\nname: agent-skill\ndescription: A test skill.\n---\n# agent-skill\nSay KIWI.\n",
  )
  .unwrap();
  std::fs::create_dir_all(agent.join("prompts")).unwrap();
  std::fs::write(
    agent.join("prompts/agent-tpl.md"),
    "---\ndescription: A test template\n---\nAgent template body.\n",
  )
  .unwrap();
  let user_text = |args: &[&str]| {
    let script = serde_json::json!({ "responses": ["ok"] });
    let (stdout, stderr, code) = run_in_home(home.path(), args, &script);
    assert_eq!(code, 0, "stderr: {stderr}");
    stdout
      .lines()
      .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
      .find(|line| line["type"] == "message_start" && line["message"]["role"] == "user")
      .map(|line| line["message"]["content"][0]["text"].clone())
      .expect("the user message")
  };
  let expanded = |text: &serde_json::Value, needle: &str| {
    text.as_str().is_some_and(|text| text.contains(needle))
  };
  let skill = user_text(&["--mode", "json", "-p", "/skill:agent-skill"]);
  assert!(expanded(&skill, "Say KIWI."), "{skill}");
  let template = user_text(&["--mode", "json", "-p", "/agent-tpl"]);
  assert!(expanded(&template, "Agent template body."), "{template}");
  let skill = user_text(&["--mode", "json", "--no-skills", "-p", "/skill:agent-skill"]);
  assert_eq!(skill, "/skill:agent-skill");
  let template = user_text(&[
    "--mode",
    "json",
    "--no-prompt-templates",
    "-p",
    "/agent-tpl",
  ]);
  assert_eq!(template, "/agent-tpl");
}

#[test]
fn print_mode_json_streams_only_the_model_call_of_a_codemode_script() {
  let home = isolated_home();
  std::fs::write(home.path().join("a.txt"), "alpha\n").unwrap();
  std::fs::write(home.path().join("b.txt"), "beta\n").unwrap();
  let code = concat!(
        "const a = await tools.read({ i: \"Reading a\", path: \"a.txt\" });\n",
        "const b = await tools.read({ i: \"Reading b\", path: \"b.txt\" });\n",
        "return (a.includes(\"alpha\") ? \"alpha\" : \"?\") + \"+\" + (b.includes(\"beta\") ? \"beta\" : \"?\");",
    );
  let script = serde_json::json!({ "responses": [
        { "content": [{ "type": "toolCall", "name": "codemode", "arguments": { "code": code } }] },
        "done",
    ] });
  let (stdout, stderr, status) = run_in_home(
    home.path(),
    &["--mode", "json", "-p", "run the script"],
    &script,
  );
  eukhe::assert_unjudged(Some(status), &stderr);
  let events: Vec<serde_json::Value> = stdout
    .lines()
    .map(serde_json::from_str)
    .collect::<Result<_, _>>()
    .unwrap();
  let tool_frames: Vec<&serde_json::Value> = events
    .iter()
    .filter(|event| {
      event["type"]
        .as_str()
        .is_some_and(|kind| kind.starts_with("tool_execution_"))
    })
    .collect();
  let starts_and_ends: Vec<(&str, &str)> = tool_frames
    .iter()
    .filter(|event| event["type"] != "tool_execution_update")
    .map(|event| {
      (
        event["type"].as_str().unwrap(),
        event["toolName"].as_str().unwrap(),
      )
    })
    .collect();
  assert_eq!(
    starts_and_ends,
    [
      ("tool_execution_start", "codemode"),
      ("tool_execution_end", "codemode")
    ],
    "{tool_frames:#?}"
  );
  let call_id = &tool_frames[0]["toolCallId"];
  assert!(
    tool_frames
      .iter()
      .all(|event| event["toolCallId"] == *call_id),
    "{tool_frames:#?}"
  );
  let end = tool_frames.last().unwrap();
  assert_eq!(end["isError"], false, "{end:#}");
  let text = end["result"]["content"]
    .as_array()
    .unwrap()
    .iter()
    .filter_map(|block| block["text"].as_str())
    .collect::<String>();
  assert!(text.contains("alpha+beta"), "{end:#}");
}

#[test]
fn print_mode_reports_provider_errors_as_exit_one() {
  let script = serde_json::json!({ "responses": [] });
  let (stdout, stderr, code) = run(&["-p", "hi"], &script);
  assert_eq!(code, 1);
  assert_eq!(stdout, "");
  assert_ne!(stderr, "");
}

fn isolated_home() -> tempfile::TempDir {
  tempfile::TempDir::new().unwrap()
}

fn command_in_home(
  home: &std::path::Path,
  args: &[&str],
  script: &serde_json::Value,
) -> std::process::Command {
  let mut command = eukhe_command();
  command
    .args(args)
    .env("HOME", home)
    .env("EUKHE_FAUX_SCRIPT", script.to_string())
    .env_remove("EUKHE_CODING_AGENT_DIR")
    .env_remove("EUKHE_SESSION_DIR")
    .env_remove("EUKHE_CODING_AGENT_SESSION_DIR")
    .env_remove("RLM_DEPTH")
    .current_dir(home);
  command
}

fn run_in_home(
  home: &std::path::Path,
  args: &[&str],
  script: &serde_json::Value,
) -> (String, String, i32) {
  let output = command_in_home(home, args, script)
    .output()
    .expect("binary present");
  (
    String::from_utf8_lossy(&output.stdout).to_string(),
    String::from_utf8_lossy(&output.stderr).to_string(),
    output.status.code().unwrap_or(-1),
  )
}

fn session_files(home: &std::path::Path) -> Vec<std::path::PathBuf> {
  session_dirs(&home.join(".eukhe/sessions"))
}

fn storage_id(dir: &std::path::Path) -> String {
  dir.file_name().unwrap().to_string_lossy().into_owned()
}

fn leased_session_files(home: &std::path::Path) -> Vec<String> {
  let mut leased = Vec::new();
  let Ok(entries) = std::fs::read_dir(home.join(".eukhe/session-leases")) else {
    return leased;
  };
  for entry in entries.flatten() {
    let Ok(text) = std::fs::read_to_string(entry.path().join("owner.json")) else {
      continue;
    };
    let Ok(owner) = serde_json::from_str::<serde_json::Value>(&text) else {
      continue;
    };
    if let Some(path) = owner.get("sessionPath").and_then(serde_json::Value::as_str) {
      leased.push(path.to_string());
    }
  }
  leased
}

#[test]
fn print_mode_persists_a_session_file_by_default() {
  let home = isolated_home();
  let script = serde_json::json!({ "responses": ["persisted answer"] });
  let (stdout, stderr, code) = run_in_home(home.path(), &["-p", "hello there"], &script);
  assert_eq!(code, 0, "stderr: {stderr}");
  assert_eq!(stdout, "persisted answer\n");

  let files = session_files(home.path());
  assert_eq!(files.len(), 1, "one session storage, got {files:?}");
  let transcript = read_transcript(&files[0]);

  assert_eq!(transcript.agent["model"]["provider"], "faux");
  assert!(transcript.agent["thinkingLevel"].is_string());
  let cwd = home.path().canonicalize().expect("canonical home");
  assert_eq!(transcript.agent["cwd"], cwd.display().to_string());
  let texts = transcript.message_texts();
  let user_at = texts.iter().position(|text| text == "hello there");
  let answer_at = texts.iter().position(|text| text == "persisted answer");
  assert!(user_at.is_some() && user_at < answer_at, "{texts:?}");
  assert_eq!(transcript.of_kind("pi.user").len(), 1);
  assert_eq!(transcript.of_kind("pi.assistant").len(), 1);
}

#[test]
fn print_mode_no_session_writes_nothing() {
  let home = isolated_home();
  let script = serde_json::json!({ "responses": ["gone"] });
  let (stdout, stderr, code) = run_in_home(home.path(), &["-p", "hi", "--no-session"], &script);
  assert_eq!(code, 0, "stderr: {stderr}");
  assert_eq!(stdout, "gone\n");
  assert_eq!(session_files(home.path()), [] as [std::path::PathBuf; 0]);
}

#[test]
fn print_mode_resume_appends_to_the_same_session_file() {
  let home = isolated_home();
  let script = serde_json::json!({ "responses": ["first answer"] });
  let (stdout, stderr, code) = run_in_home(home.path(), &["-p", "first"], &script);
  assert_eq!(code, 0, "stderr: {stderr}");
  assert_eq!(stdout, "first answer\n");
  let files = session_files(home.path());
  assert_eq!(files.len(), 1);

  let session_id = storage_id(&files[0]);
  let before = read_transcript(&files[0]).entries.len();

  let selector = &session_id[..8];
  let script = serde_json::json!({ "responses": ["second answer"] });
  let (stdout, stderr, code) = run_in_home(
    home.path(),
    &["--resume", selector, "-p", "second"],
    &script,
  );
  assert_eq!(code, 0, "stderr: {stderr}");
  assert_eq!(stdout, "second answer\n");

  let after_files = session_files(home.path());
  assert_eq!(after_files.len(), 1, "resume reuses the saved session");
  let transcript = read_transcript(&after_files[0]);
  assert!(
    transcript.entries.len() > before,
    "new entries were appended"
  );
  assert!(transcript.message_texts().contains(&"second".to_owned()));
}

#[test]
fn print_mode_continue_recent_reuses_the_latest_session() {
  let home = isolated_home();
  let script = serde_json::json!({ "responses": ["one"] });
  let (_, _, code) = run_in_home(home.path(), &["-p", "one"], &script);
  assert_eq!(code, 0);
  assert_eq!(session_files(home.path()).len(), 1);

  let script = serde_json::json!({ "responses": ["two"] });
  let (stdout, stderr, code) = run_in_home(home.path(), &["--continue", "-p", "two"], &script);
  assert_eq!(code, 0, "stderr: {stderr}");
  assert_eq!(stdout, "two\n");
  assert_eq!(
    session_files(home.path()).len(),
    1,
    "continue reuses the saved session"
  );
}

#[test]
fn print_mode_continue_after_a_kill_steers_the_resumed_run() {
  let home = isolated_home();
  let script = serde_json::json!({
      "responses": [
          { "content": [{ "type": "toolCall", "name": "bash",
                          "arguments": { "script": "echo one >> steps.txt" } }] },
          { "text": "too late", "delayMs": 600_000 },
      ]
  });
  let mut child = command_in_home(home.path(), &["-p", "the task"], &script)
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .spawn()
    .expect("binary present");
  let started = std::time::Instant::now();
  while !session_files(home.path())
    .iter()
    .any(|dir| storage_contains(dir, r#""role":"toolResult""#))
  {
    assert!(
      started.elapsed() < std::time::Duration::from_secs(60),
      "the tool result never reached the session"
    );
    assert!(
      child.try_wait().expect("the run's status").is_none(),
      "the run ended before the kill"
    );
    std::thread::sleep(std::time::Duration::from_millis(20));
  }
  child.kill().expect("kill the run");
  child.wait().expect("reap the run");

  let script = serde_json::json!({
      "responses": [
          { "content": [{ "type": "toolCall", "name": "bash",
                          "arguments": { "script": "echo two >> steps.txt" } }] },
          { "userText": true },
      ],
      "judge": ["PASS"],
  });
  let (stdout, stderr, code) =
    run_in_home(home.path(), &["--continue", "-p", "continue it"], &script);
  let steps = std::fs::read_to_string(home.path().join("steps.txt")).expect("the steps' file");
  assert_eq!(
    (code, stdout.as_str(), steps.as_str()),
    (0, "the task\n\ncontinue it\n", "one\ntwo\n"),
    "stderr: {stderr}"
  );
}

#[test]
fn print_mode_releases_the_session_lease_when_the_run_ends() {
  let home = isolated_home();
  let script = serde_json::json!({ "responses": ["leased answer"] });
  let (stdout, stderr, code) = run_in_home(home.path(), &["-p", "hi"], &script);
  assert_eq!(code, 0, "stderr: {stderr}");
  assert_eq!(stdout, "leased answer\n");
  let files = session_files(home.path());
  assert_eq!(files.len(), 1, "one session file, got {files:?}");
  assert!(
    leased_session_files(home.path()).is_empty(),
    "the ended run left a lease owner behind"
  );
}

#[test]
fn print_mode_resume_unknown_selector_fails_with_browse_hint() {
  let home = isolated_home();
  let script = serde_json::json!({ "responses": [] });
  let (stdout, stderr, code) =
    run_in_home(home.path(), &["--resume", "deadbeef", "-p", "hi"], &script);
  assert_eq!(code, 1);
  assert_eq!(stdout, "");
  assert!(
    stderr.contains("No session found matching 'deadbeef'"),
    "stderr: {stderr}"
  );
  assert!(
    stderr.contains("Open eukhe and press left-arrow to browse sessions."),
    "stderr: {stderr}"
  );
}

#[test]
fn print_mode_thinking_max_persists_the_clamped_high_level() {
  let home = isolated_home();
  let script = serde_json::json!({ "reasoning": true, "responses": ["clamped answer"] });
  let (stdout, stderr, code) =
    run_in_home(home.path(), &["-p", "--thinking", "max", "hello"], &script);
  assert_eq!(code, 0, "stderr: {stderr}");
  assert_eq!(stdout, "clamped answer\n");

  let files = session_files(home.path());
  assert_eq!(files.len(), 1, "one session storage, got {files:?}");
  assert_eq!(read_transcript(&files[0]).agent["thinkingLevel"], "high");
}

#[test]
fn print_mode_thinking_clamps_to_off_for_non_reasoning_models() {
  let home = isolated_home();
  let script = serde_json::json!({ "responses": ["plain answer"] });
  let (stdout, stderr, code) =
    run_in_home(home.path(), &["-p", "--thinking", "high", "hello"], &script);
  assert_eq!(code, 0, "stderr: {stderr}");
  assert_eq!(stdout, "plain answer\n");

  let files = session_files(home.path());
  assert_eq!(files.len(), 1, "one session storage, got {files:?}");
  assert_eq!(read_transcript(&files[0]).agent["thinkingLevel"], "off");
}

fn write_compaction_settings(home: &std::path::Path, settings: &serde_json::Value) {
  let agent = home.join(".eukhe");
  std::fs::create_dir_all(&agent).unwrap();
  std::fs::write(agent.join("settings.json"), settings.to_string()).unwrap();
}

fn overflow_error(delay_ms: u64) -> serde_json::Value {
  let mut entry = serde_json::json!({
      "content": [{ "type": "text", "text": "" }],
      "stopReason": "error",
      "errorMessage": "prompt is too long: 213462 tokens > 200000 maximum",
  });
  if delay_ms > 0 {
    entry["delayMs"] = serde_json::json!(delay_ms);
  }
  entry
}

fn compactable_settings() -> serde_json::Value {
  serde_json::json!({
      "compaction": { "enabled": true, "reserveTokens": 1, "keepRecentTokens": 10 }
  })
}

const OVERFLOW_RECOVERY_FAILED: &str = "Context overflow recovery failed after one compact-and-retry attempt. Try reducing context or switching to a larger-context model.";

#[test]
fn print_mode_overflow_compacts_retries_once_then_reports() {
  let home = isolated_home();
  write_compaction_settings(home.path(), &compactable_settings());
  let script = serde_json::json!({
      "responses": [
          {"text": "seed reply"},
          overflow_error(0),
          {"text": "the summary"},
          overflow_error(50),
      ]
  });
  let seed = format!("seed turn {}", "x".repeat(48_000));
  let probe = format!("overflow probe {}", "x".repeat(48_000));
  let (stdout, stderr, code) = run_in_home(home.path(), &["-p", &seed, &probe], &script);
  assert_eq!(code, 1, "stderr: {stderr}");
  assert!(stdout.is_empty(), "stdout: {stdout}");
  let error_at = stderr
    .find("prompt is too long: 213462 tokens > 200000 maximum")
    .expect("the overflow error surfaces");
  let reported_at = stderr
    .find(OVERFLOW_RECOVERY_FAILED)
    .expect("the reported failure row surfaces");
  assert!(
    error_at < reported_at,
    "the primary error precedes the reported outcome row: {stderr}"
  );
  let files = session_files(home.path());
  assert_eq!(files.len(), 1);
  let transcript = read_transcript(&files[0]);
  assert_eq!(
    transcript.of_kind("pi.compaction").len(),
    1,
    "one compaction entry"
  );
  let outcomes = transcript.custom_rows("compaction_outcome");
  let outcome = outcomes.first().expect("the durable outcome row");
  let outcome_content = serde_json::to_string(&outcome["content"]).unwrap();
  assert!(outcome_content.contains(OVERFLOW_RECOVERY_FAILED));
  assert_eq!(outcome["details"]["reason"], "overflow");
  assert_eq!(outcome["details"]["outcome"], "failed");
  assert_eq!(
    transcript.of_kind("pi.user").len(),
    2,
    "the retry re-issued without re-adding the prompt"
  );
}

#[test]
fn print_mode_overflow_retry_recovers_the_turn() {
  let home = isolated_home();
  write_compaction_settings(home.path(), &compactable_settings());
  let script = serde_json::json!({
      "responses": [
          {"text": "seed reply"},
          overflow_error(0),
          {"text": "the summary"},
          {"text": "recovered reply"},
      ]
  });
  let seed = format!("seed turn {}", "x".repeat(48_000));
  let probe = format!("overflow probe {}", "x".repeat(48_000));
  let (stdout, stderr, code) = run_in_home(home.path(), &["-p", &seed, &probe], &script);
  assert_eq!(code, 0, "stderr: {stderr}");
  assert_eq!(stdout, "recovered reply\n");
  assert!(stderr.is_empty(), "stderr: {stderr}");
  let files = session_files(home.path());
  let transcript = read_transcript(&files[0]);
  assert_eq!(transcript.of_kind("pi.compaction").len(), 1);
  assert!(
    transcript.custom_rows("compaction_outcome").is_empty(),
    "no failure rows on a recovered retry"
  );
}

#[test]
fn print_mode_provider_retry_recovers_the_answer() {
  let home = isolated_home();
  write_compaction_settings(
    home.path(),
    &serde_json::json!({
        "retry": { "enabled": true, "maxRetries": 1, "baseDelayMs": 1 },
        "titles": { "generate": false }
    }),
  );
  let script = serde_json::json!({
      "responses": [
          {
              "content": [{ "type": "text", "text": "" }],
              "stopReason": "error",
              "errorMessage": "overloaded",
          },
          {"text": "recovered answer"},
      ]
  });
  let (stdout, stderr, code) = run_in_home(home.path(), &["-p", "hi"], &script);
  assert_eq!(code, 0, "stderr: {stderr}");
  assert_eq!(stdout, "recovered answer\n", "stderr: {stderr}");
  let files = session_files(home.path());
  let transcript = read_transcript(&files[0]);
  let outcomes = transcript.custom_rows("provider_retry_outcome");
  assert_eq!(outcomes.len(), 1, "the episode's disclosure row");
  assert_eq!(outcomes[0]["details"]["success"], true);
}

#[test]
fn print_mode_overflow_skip_surfaces_the_warning_row() {
  let home = isolated_home();
  write_compaction_settings(
    home.path(),
    &serde_json::json!({
        "compaction": { "enabled": true, "reserveTokens": 1, "keepRecentTokens": 100_000 }
    }),
  );
  let script = serde_json::json!({ "responses": [overflow_error(0)] });
  let (stdout, stderr, code) = run_in_home(home.path(), &["-p", "overflow probe"], &script);
  assert_eq!(code, 1, "stderr: {stderr}");
  assert!(stdout.is_empty(), "stdout: {stdout}");
  assert_eq!(
        stderr,
        "prompt is too long: 213462 tokens > 200000 maximum\nAuto-compaction skipped: The most recent turn alone is too large to reduce further; shrink it (e.g. clear large tool output) or switch to a larger-context model.\n"
    );
}

#[test]
fn print_mode_overflow_json_streams_the_compaction_events() {
  let home = isolated_home();
  write_compaction_settings(home.path(), &compactable_settings());
  let script = serde_json::json!({
      "responses": [
          {"text": "seed reply"},
          overflow_error(0),
          {"text": "the summary"},
          overflow_error(50),
      ]
  });
  let seed = format!("seed turn {}", "x".repeat(48_000));
  let probe = format!("overflow probe {}", "x".repeat(48_000));
  let (stdout, stderr, code) = run_in_home(
    home.path(),
    &["--mode", "json", "-p", &seed, &probe],
    &script,
  );
  assert_eq!(code, 1, "stderr: {stderr}");
  let events: Vec<serde_json::Value> = stdout
    .lines()
    .map(serde_json::from_str)
    .collect::<Result<_, _>>()
    .unwrap();
  let start_at = events
    .iter()
    .position(|event| event["type"] == "compaction_start" && event["reason"] == "overflow")
    .expect("the compaction_start event");
  let success_at = events
    .iter()
    .position(|event| {
      event["type"] == "compaction_end"
        && event["reason"] == "overflow"
        && event["willRetry"] == true
    })
    .expect("the successful compaction_end event");
  assert!(start_at < success_at);
  assert_eq!(events[success_at]["result"]["summary"], "the summary");
  assert_eq!(events[success_at]["aborted"], false);
  let retried_error_at = events
    .iter()
    .rposition(|event| {
      event["type"] == "message_end"
        && event["message"]["role"] == "assistant"
        && event["message"]["stopReason"] == "error"
    })
    .expect("the retried overflow error");
  assert!(
    success_at < retried_error_at,
    "the retried turn follows the compaction"
  );
  let users = events
    .iter()
    .filter(|event| event["type"] == "message_start" && event["message"]["role"] == "user")
    .count();
  assert_eq!(users, 2);
  let row_at = events
    .iter()
    .position(|event| {
      event["type"] == "message_end"
        && event["message"]["customType"] == "compaction_outcome"
        && event["message"]["details"]["outcome"] == "failed"
    })
    .expect("the reported outcome row");
  let row_content = serde_json::to_string(&events[row_at]["message"]["content"]).unwrap();
  assert!(row_content.contains(OVERFLOW_RECOVERY_FAILED));
  assert_eq!(events[row_at]["message"]["details"]["reason"], "overflow");
  let reported_at = events
    .iter()
    .position(|event| {
      event["type"] == "compaction_end"
        && event["reason"] == "overflow"
        && event["willRetry"] == false
    })
    .expect("the reported compaction_end event");
  assert!(
    retried_error_at < row_at && row_at < reported_at,
    "the reported row pair precedes the end event"
  );
  assert_eq!(
    events[reported_at]["errorMessage"],
    OVERFLOW_RECOVERY_FAILED
  );
  assert!(
    events[reported_at].get("errorSeverity").is_none(),
    "automatic failures carry no error severity"
  );
  assert_eq!(
    events[start_at],
    serde_json::json!({"type": "compaction_start", "reason": "overflow"}),
    "the start event carries the TS shape"
  );
}

#[test]
fn print_mode_stale_overflow_recovers_before_the_next_prompt_after_a_resume() {
  let home = isolated_home();
  write_compaction_settings(
    home.path(),
    &serde_json::json!({
        "compaction": { "enabled": false, "reserveTokens": 1, "keepRecentTokens": 10 }
    }),
  );
  let script = serde_json::json!({
      "responses": [{"text": "seed reply"}, overflow_error(0)]
  });
  let seed = format!("seed turn {}", "x".repeat(48_000));
  let probe = format!("overflow probe {}", "x".repeat(48_000));
  let (stdout, stderr, code) = run_in_home(home.path(), &["-p", &seed, &probe], &script);
  assert_eq!(code, 1, "stderr: {stderr}");
  assert_eq!(stdout, "");

  write_compaction_settings(home.path(), &compactable_settings());
  let script = serde_json::json!({
      "responses": [
          overflow_error(0),
          {"text": "the stale recovery summary"},
          {"text": "recovered after the resume"},
      ]
  });
  let (stdout, stderr, code) =
    run_in_home(home.path(), &["--continue", "-p", "next prompt"], &script);
  assert_eq!(code, 0, "stderr: {stderr}");
  assert_eq!(stdout, "recovered after the resume\n");
  assert!(stderr.is_empty(), "stderr: {stderr}");
  let files = session_files(home.path());
  assert_eq!(files.len(), 1, "the resume reuses the session file");
  assert_eq!(
    read_transcript(&files[0]).of_kind("pi.compaction").len(),
    1,
    "the overflow recovery compacted"
  );
}

#[test]
fn print_mode_json_streams_the_message_update_deltas() {
  const ANSWER: &str = "a streamed answer that takes a while to arrive in many small pieces";
  let home = isolated_home();
  let script = serde_json::json!({ "tokensPerSecond": 20, "responses": [ANSWER] });
  let (stdout, stderr, code) = run_in_home(home.path(), &["--mode", "json", "-p", "hi"], &script);
  assert_eq!(code, 0, "stderr: {stderr}");
  let events: Vec<serde_json::Value> = stdout
    .lines()
    .map(serde_json::from_str)
    .collect::<Result<_, _>>()
    .unwrap();
  let start_at = events
    .iter()
    .position(|event| event["type"] == "message_start" && event["message"]["role"] == "assistant")
    .expect("the assistant message_start");
  let end_at = events
    .iter()
    .position(|event| event["type"] == "message_end" && event["message"]["role"] == "assistant")
    .expect("the assistant message_end");
  let updates: Vec<&serde_json::Value> = events[start_at..end_at]
    .iter()
    .filter(|event| event["type"] == "message_update")
    .collect();
  assert!(
    updates
      .iter()
      .any(|update| update["assistantMessageEvent"]["type"] == "text_delta"),
    "the stream carries the deltas: {updates:?}"
  );
  let text = |event: &serde_json::Value| {
    event["message"]["content"][0]["text"]
      .as_str()
      .unwrap_or_default()
      .to_owned()
  };
  let mut rebuilt = text(&events[start_at]);
  for update in &updates {
    let keys: Vec<&str> = update
      .as_object()
      .unwrap()
      .keys()
      .map(String::as_str)
      .collect();
    assert_eq!(keys, ["type", "assistantMessageEvent"], "{update}");
    if update["assistantMessageEvent"]["type"] == "text_delta" {
      rebuilt.push_str(update["assistantMessageEvent"]["delta"].as_str().unwrap());
    }
    assert!(
      ANSWER.starts_with(&rebuilt),
      "a prefix of the answer: {rebuilt:?}"
    );
  }
  assert!(
    rebuilt.len() > text(&events[start_at]).len(),
    "the deltas add text"
  );
  assert_eq!(rebuilt, ANSWER, "the deltas complete the answer");
  assert_eq!(text(&events[end_at]), ANSWER);
}

#[test]
fn print_mode_json_streams_a_fast_answer_start_to_end() {
  let script = serde_json::json!({ "responses": ["fast answer"] });
  let (stdout, stderr, code) = run(&["--mode", "json", "-p", "hi"], &script);
  assert_eq!(code, 0, "stderr: {stderr}");
  let events: Vec<serde_json::Value> = stdout
    .lines()
    .map(serde_json::from_str)
    .collect::<Result<_, _>>()
    .unwrap();
  let start_at = events
    .iter()
    .position(|event| event["type"] == "message_start" && event["message"]["role"] == "assistant")
    .expect("the assistant message_start");
  let end_at = events
    .iter()
    .position(|event| event["type"] == "message_end" && event["message"]["role"] == "assistant")
    .expect("the assistant message_end");
  let streamed: String = events[start_at]["message"]["content"]
    .as_array()
    .into_iter()
    .flatten()
    .filter_map(|block| block["text"].as_str())
    .collect();
  let updates: Vec<&serde_json::Value> = events[start_at..end_at]
    .iter()
    .filter(|event| event["type"] == "message_update")
    .collect();
  let kinds: Vec<&str> = updates
    .iter()
    .map(|update| update["assistantMessageEvent"]["type"].as_str().unwrap())
    .collect();
  assert!(!updates.is_empty(), "the stream carries updates");
  assert_eq!(kinds.last(), Some(&"text_end"), "{kinds:?}");
  let rebuilt = updates
    .iter()
    .filter(|update| update["assistantMessageEvent"]["type"] == "text_delta")
    .fold(streamed, |mut text, update| {
      text.push_str(update["assistantMessageEvent"]["delta"].as_str().unwrap());
      text
    });
  assert_eq!(rebuilt, "fast answer");
  assert_eq!(
    events[end_at]["message"]["content"][0]["text"],
    "fast answer"
  );
}

#[test]
fn print_mode_json_streams_the_threshold_compaction_pair() {
  let home = isolated_home();
  write_compaction_settings(
    home.path(),
    &serde_json::json!({
        "compaction": { "enabled": true, "reserveTokens": 10_000, "keepRecentTokens": 10 }
    }),
  );
  let script = serde_json::json!({
      "contextWindow": 24000,
      "responses": [
          {"text": "seed reply"},
          {"text": "crossing reply"},
          {"text": "the compaction summary"},
          {"text": "the compaction summary"},
          {"text": "the compaction summary"},
          {"text": "after reply"},
      ]
  });
  let first = "seed turn".to_string();
  let second = format!("crossing turn {}", "history ".repeat(12_000));
  let third = "after the crossing".to_string();
  let (stdout, stderr, code) = run_in_home(
    home.path(),
    &["--mode", "json", "-p", &first, &second, &third],
    &script,
  );
  assert_eq!(code, 0, "stderr: {stderr}");
  let events: Vec<serde_json::Value> = stdout
    .lines()
    .map(serde_json::from_str)
    .collect::<Result<_, _>>()
    .unwrap();
  let start_at = events
    .iter()
    .position(|event| event["type"] == "compaction_start")
    .expect("the compaction_start event");
  assert_eq!(
    events[start_at],
    serde_json::json!({ "type": "compaction_start", "reason": "threshold" })
  );
  let last_user_end = events
    .iter()
    .rposition(|event| event["type"] == "message_end" && event["message"]["role"] == "user")
    .expect("the last user message");
  let answer_at = events
    .iter()
    .rposition(|event| event["type"] == "message_start" && event["message"]["role"] == "assistant")
    .expect("the last answer");
  assert!(last_user_end < start_at);
  assert_eq!(
    events
      .iter()
      .filter(|event| event["type"] == "compaction_start")
      .count(),
    1,
    "one compaction"
  );
  assert_eq!(
    events
      .iter()
      .filter(|event| event["type"] == "turn_start")
      .count(),
    3,
    "exactly three runs"
  );
  let end_at = events
    .iter()
    .position(|event| event["type"] == "compaction_end")
    .expect("the compaction_end event");
  assert!(start_at < end_at && end_at < answer_at);
  assert_eq!(events[end_at]["reason"], "threshold");
  assert_eq!(
    events[end_at]["result"]["summary"],
    "the compaction summary"
  );
  assert_eq!(events[end_at]["aborted"], false);
  assert_eq!(events[end_at]["willRetry"], false);
  assert!(events[end_at].get("errorMessage").is_none());
  let files = session_files(home.path());
  assert_eq!(files.len(), 1);
  assert!(
    !read_transcript(&files[0])
      .of_kind("pi.compaction")
      .is_empty(),
    "the compaction persisted"
  );
}

fn run_in_home_cwd(
  home: &std::path::Path,
  cwd: &std::path::Path,
  args: &[&str],
  script: &serde_json::Value,
) -> (String, String, i32) {
  let output = eukhe_command()
    .args(args)
    .env("HOME", home)
    .env("EUKHE_FAUX_SCRIPT", script.to_string())
    .env_remove("EUKHE_CODING_AGENT_DIR")
    .env_remove("EUKHE_SESSION_DIR")
    .env_remove("EUKHE_CODING_AGENT_SESSION_DIR")
    .env_remove("RLM_DEPTH")
    .current_dir(cwd)
    .output()
    .expect("binary present");
  (
    String::from_utf8_lossy(&output.stdout).to_string(),
    String::from_utf8_lossy(&output.stderr).to_string(),
    output.status.code().unwrap_or(-1),
  )
}

#[test]
fn print_mode_fork_copies_the_session_into_a_new_file() {
  let home = isolated_home();
  let script = serde_json::json!({ "responses": ["first answer"] });
  let (stdout, _, code) = run_in_home(home.path(), &["-p", "first"], &script);
  assert_eq!(code, 0);
  assert_eq!(stdout, "first answer\n");
  let files = session_files(home.path());
  assert_eq!(files.len(), 1);
  let source = &files[0];
  let session_id = storage_id(source);

  let selector = session_id[..8].to_string();
  let script = serde_json::json!({ "responses": ["second answer"] });
  let (stdout, stderr, code) = run_in_home(
    home.path(),
    &["--fork", selector.as_str(), "-p", "second"],
    &script,
  );
  assert_eq!(code, 0, "stderr: {stderr}");
  assert_eq!(stdout, "second answer\n");

  let after = session_files(home.path());
  assert_eq!(after.len(), 2, "fork creates a new session storage");
  let fork = after
    .iter()
    .find(|path| path.as_path() != source.as_path())
    .expect("the fork storage");
  assert!(
    !read_transcript(source)
      .message_texts()
      .contains(&"second".to_owned()),
    "the source keeps its entries untouched"
  );
  assert_ne!(storage_id(fork), session_id);
  let texts = read_transcript(fork).message_texts();
  assert!(texts.contains(&"first".to_owned()), "{texts:?}");
  assert!(texts.contains(&"second".to_owned()), "{texts:?}");
  assert!(texts.contains(&"second answer".to_owned()), "{texts:?}");
}

#[test]
fn print_mode_fork_imports_a_global_session_into_this_cwd() {
  let home = isolated_home();
  let project = home.path().join("other-project");
  std::fs::create_dir_all(&project).expect("project dir");
  let project = project.canonicalize().expect("canonical project dir");
  let script = serde_json::json!({ "responses": ["global answer"] });
  let (stdout, _, code) = run_in_home(home.path(), &["-p", "origin"], &script);
  assert_eq!(code, 0);
  assert_eq!(stdout, "global answer\n");
  let files = session_files(home.path());
  assert_eq!(files.len(), 1);
  let session_id = storage_id(&files[0]);
  let selector = session_id[..8].to_string();

  let script = serde_json::json!({ "responses": ["resumed here"] });
  let (stdout, stderr, code) = run_in_home_cwd(
    home.path(),
    &project,
    &["--resume", selector.as_str(), "-p", "resume here"],
    &script,
  );
  assert_eq!(code, 0, "stderr: {stderr}");
  assert_eq!(stdout, "resumed here\n");
  assert!(
    stderr.contains(&format!(
      "eukhe: session {selector} belongs to another project"
    )),
    "stderr: {stderr}"
  );

  let script = serde_json::json!({ "responses": ["forked into the project"] });
  let (stdout, stderr, code) = run_in_home_cwd(
    home.path(),
    &project,
    &["--fork", selector.as_str(), "-p", "continue here"],
    &script,
  );
  assert_eq!(code, 0, "stderr: {stderr}");
  assert_eq!(stdout, "forked into the project\n");
  let after = session_files(home.path());
  assert_eq!(after.len(), 3);
  let forks: Vec<_> = after
    .iter()
    .filter(|path| path.as_path() != files[0].as_path())
    .map(|fork| read_transcript(fork))
    .collect();
  for fork in &forks {
    assert_eq!(
      fork.agent["cwd"],
      project.display().to_string(),
      "the fork adopts the TARGET cwd"
    );
    let texts = fork.message_texts();
    assert!(texts.contains(&"origin".to_owned()), "{texts:?}");
  }
  for prompt in ["resume here", "continue here"] {
    assert!(
      forks
        .iter()
        .any(|fork| fork.message_texts().contains(&prompt.to_owned())),
      "a fork holds {prompt}"
    );
  }
}

#[test]
fn print_mode_fork_rejects_empty_sources_and_conflicting_flags() {
  let home = isolated_home();
  let sessions = home.path().join(".eukhe/sessions");
  std::fs::create_dir_all(&sessions).expect("sessions dir");
  let empty = sessions.join("empty-session.jsonl");
  std::fs::write(&empty, "").expect("empty session");
  let script = serde_json::json!({ "responses": ["never"] });
  let (stdout, stderr, code) = run_in_home(
    home.path(),
    &["--fork", empty.display().to_string().as_str(), "-p", "hi"],
    &script,
  );
  assert_eq!(code, 1);
  assert_eq!(stdout, "");
  assert!(
    stderr.contains("Cannot fork: source session file is empty or invalid:"),
    "stderr: {stderr}"
  );

  let (stdout, stderr, code) = run_in_home(
    home.path(),
    &[
      "--fork",
      "empty-session",
      "--resume",
      "empty-session",
      "-p",
      "hi",
    ],
    &script,
  );
  assert_eq!(code, 2);
  assert_eq!(stdout, "");
  assert!(
    stderr.contains("--fork cannot be combined with --resume"),
    "stderr: {stderr}"
  );
  assert!(
    session_files(home.path()).is_empty() || {
      let files = session_files(home.path());
      files.iter().all(|path| *path == empty)
    }
  );
}

fn write_file() -> serde_json::Value {
  serde_json::json!({
      "content": [{ "type": "toolCall", "name": "bash", "arguments": { "script": "echo a > w1.txt" } }]
  })
}

#[test]
fn an_answer_that_lists_items_left_exits_one_with_them() {
  let script = serde_json::json!({
      "responses": [
          write_file(),
          { "text": "Items done: W1. Items left: W2 (blocked), W3 (no network)." },
      ],
      "judge": ["FAIL\n- W2 (blocked)\n- W3 (no network)"],
  });
  let (stdout, stderr, code) = run(&["--mode", "json", "-p", "do the work list"], &script);
  assert_eq!(code, 1, "stderr: {stderr}");
  assert!(
        stderr.contains(
            "eukhe: the task is incomplete: its final answer states work left\neukhe: remaining:\n- W2 (blocked)\n- W3 (no network)"
        ),
        "stderr: {stderr}"
    );
  let last: serde_json::Value =
    serde_json::from_str(stdout.lines().last().expect("a record")).unwrap();
  assert_eq!(
    (&last["type"], &last["remaining"]),
    (
      &serde_json::json!("task_incomplete"),
      &serde_json::json!(["W2 (blocked)", "W3 (no network)"])
    ),
    "last record: {last}"
  );
}

#[test]
fn a_done_answer_exits_zero() {
  let script = serde_json::json!({
      "responses": [write_file(), { "text": "Items done: W1, W2." }],
      "judge": ["PASS"],
  });
  let (stdout, stderr, code) = run(&["-p", "do the work list"], &script);
  assert_eq!(
    (code, stdout.as_str(), stderr.as_str()),
    (0, "Items done: W1, W2.\n", "")
  );
}

#[test]
fn a_plain_answer_is_never_judged() {
  let read_only = serde_json::json!({
      "content": [{ "type": "toolCall", "name": "bash", "arguments": { "script": "ls" } }]
  });
  for (responses, answer) in [
    (serde_json::json!([{ "text": "4" }]), "4"),
    (
      serde_json::json!([read_only, { "text": "Left: nothing to do here." }]),
      "Left: nothing to do here.",
    ),
  ] {
    let script = serde_json::json!({
        "responses": responses,
        "judge": ["FAIL\nthe judge was asked"],
    });
    let (stdout, stderr, code) = run(&["-p", "what is here?"], &script);
    assert_eq!(
      (code, stdout.as_str(), stderr.as_str()),
      (0, format!("{answer}\n").as_str(), "")
    );
  }
}

#[test]
fn unfinished_work_without_a_valid_judge_script_never_counts_as_done() {
  for judge in [
    None,
    Some(serde_json::json!("PASS")),
    Some(serde_json::json!([null, "PASS"])),
  ] {
    let mut script = serde_json::json!({
      "responses": [write_file(), { "text": "W1 done. W2 remains blocked." }],
    });
    if let Some(judge) = judge {
      script["judge"] = judge;
    }
    let (stdout, stderr, code) = run(&["--mode", "json", "-p", "do W1 and W2"], &script);
    eukhe::assert_unjudged(Some(code), &stderr);
    let last: serde_json::Value =
      serde_json::from_str(stdout.lines().last().expect("a record")).unwrap();
    assert_eq!(last["type"], "task_unjudged", "{last}");
    assert!(stdout.contains("W2 remains blocked."), "{stdout}");
  }
}

#[test]
fn an_unjudged_answer_exits_three() {
  for (judge, reason) in [
    (
      serde_json::json!(["maybe"]),
      "expected one verdict, PASS or FAIL alone on the first line: maybe",
    ),
    (
      serde_json::json!(["PASS\nFAIL"]),
      "expected one verdict, PASS or FAIL alone on the first line: PASS",
    ),
    (
      serde_json::json!([]),
      "the faux script's judge replies ran out",
    ),
  ] {
    let script = serde_json::json!({
        "responses": [write_file(), { "text": "all done" }],
        "judge": judge,
    });
    let (stdout, stderr, code) = run(&["--mode", "json", "-p", "do the work list"], &script);
    assert_eq!(code, 3, "stderr: {stderr}");
    assert!(
            stderr.contains(&format!(
                "eukhe: the final answer could not be judged ({reason}): exit 3, the run counts as not done"
            )),
            "stderr: {stderr}"
        );
    let last: serde_json::Value =
      serde_json::from_str(stdout.lines().last().expect("a record")).unwrap();
    assert_eq!(last["type"], "task_unjudged", "last record: {last}");
  }
}

#[test]
fn a_stalled_autonomous_run_is_steered_once_then_ends_not_done() {
  let responses: Vec<serde_json::Value> = (0..8)
    .map(|_| serde_json::json!({ "text": "Waiting for the build." }))
    .collect();
  let script = serde_json::json!({ "responses": responses });
  let home = isolated_home();
  let (stdout, stderr, code) = run_in_home(
    home.path(),
    &[
      "--mode",
      "json",
      "--auto",
      "-p",
      "/accept clear",
      "do the work list",
    ],
    &script,
  );
  assert_eq!(code, 1, "stderr: {stderr}");
  let reason = "no progress: 6 autonomous continuations in a row made no tool call with a new result, also after the harness asked for another approach";
  assert!(
    stderr.contains(&format!(
      "eukhe: the task is incomplete: the autonomous run ended, not done: {reason}"
    )),
    "stderr: {stderr}"
  );
  assert!(
    stdout.contains("[autonomous: change approach] 3 autonomous continuations in a row"),
    "the steer reached the model: {stdout}"
  );
  let last: serde_json::Value =
    serde_json::from_str(stdout.lines().last().expect("a record")).unwrap();
  assert_eq!(
    (&last["type"], &last["reason"]),
    (
      &serde_json::json!("task_incomplete"),
      &serde_json::json!(reason)
    ),
    "last record: {last}"
  );
  let (output, errors, resumed) = run_in_home(
    home.path(),
    &["--continue", "--mode", "json", "-p", "/autonomous off"],
    &serde_json::json!({ "responses": [] }),
  );
  assert_eq!(resumed, 0, "{errors}");
  assert!(!output.contains("task_incomplete"), "{output}");
}

#[test]
fn a_stalled_autonomous_run_keeps_the_unfinished_items_in_one_outcome() {
  let mut responses = vec![write_file()];
  responses.extend((0..8).map(|_| serde_json::json!({ "text": "Waiting for the build." })));
  let script = serde_json::json!({
      "responses": responses,
      "judge": ["FAIL\n- W2 (blocked)"],
  });
  let (stdout, stderr, code) = run(
    &[
      "--mode",
      "json",
      "--auto",
      "-p",
      "/accept clear",
      "do the work list",
    ],
    &script,
  );
  assert_eq!(code, 1, "stderr: {stderr}");
  let reason = "no progress: 6 autonomous continuations in a row made no tool call with a new result, also after the harness asked for another approach";
  assert!(
    stderr.contains(&format!(
      "eukhe: the task is incomplete: the autonomous run ended, not done: {reason}"
    )),
    "stderr: {stderr}"
  );
  assert!(
    stderr.contains("eukhe: remaining: W2 (blocked)"),
    "stderr: {stderr}"
  );
  let outcomes: Vec<serde_json::Value> = stdout
    .lines()
    .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
    .filter(|record| {
      record["type"]
        .as_str()
        .is_some_and(|kind| kind.starts_with("task_"))
    })
    .collect();
  assert_eq!(outcomes.len(), 1, "one terminal outcome: {stdout}");
  let last = &outcomes[0];
  assert_eq!(
    (&last["type"], &last["reason"], &last["remaining"]),
    (
      &serde_json::json!("task_incomplete"),
      &serde_json::json!(reason),
      &serde_json::json!(["W2 (blocked)"])
    ),
    "last record: {last}"
  );
}
