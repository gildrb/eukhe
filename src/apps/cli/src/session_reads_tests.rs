use super::*;
use std::path::Path;

use serde_json::{json, Value};
use tempfile::TempDir;

/// The legacy fixture's header row.
const HEADER: &str = r#"{"type":"session","version":3,"id":"readfix","timestamp":"2026-01-01T00:00:00.000Z","cwd":"/tmp"}"#;
/// One user turn, its answer (a text block and a tool call), and the
/// tool result the call asked for: the fixture's three message rows.
const USER_ROW: &str = r#"{"type":"message","id":"m0u","parentId":"info","timestamp":"2026-01-01T00:00:00.000Z","message":{"role":"user","content":"hi","timestamp":0}}"#;
const ASSISTANT_ROW: &str = r#"{"type":"message","id":"m0a","parentId":"m0u","timestamp":"2026-01-01T00:00:00.000Z","message":{"role":"assistant","content":[{"type":"text","text":"hello"},{"type":"toolCall","id":"call-1","name":"bash","arguments":{"cmd":"ls"}}],"api":"openai-completions","provider":"battery","model":"mock-1","usage":{"input":1,"output":1,"cacheRead":0,"cacheWrite":0,"totalTokens":2,"cost":{"input":0.0,"output":0.0,"cacheRead":0.0,"cacheWrite":0.0,"total":0.0}},"stopReason":"toolUse","timestamp":1}}"#;
const TOOL_RESULT_ROW: &str = r#"{"type":"message","id":"m0t","parentId":"m0a","timestamp":"2026-01-01T00:00:00.000Z","message":{"role":"toolResult","toolCallId":"call-1","toolName":"bash","content":[{"type":"text","text":"out"}],"isError":false,"timestamp":2}}"#;

/// `argv` as owned strings.
fn strings(values: &[&str]) -> Vec<String> {
  values.iter().map(|value| (*value).to_string()).collect()
}

/// The fixture's legacy file: the header, then the exchange. The rows
/// form the version-3 tree the import follows from its leaf.
fn write_legacy_fixture(dir: &Path) -> PathBuf {
  let file = dir.join("readfix.jsonl");
  std::fs::write(
    &file,
    [HEADER, USER_ROW, ASSISTANT_ROW, TOOL_RESULT_ROW]
      .map(|row| format!("{row}\n"))
      .concat(),
  )
  .expect("write fixture");
  file
}

/// The durable storage the fixture imports into (`<stem>/`), created
/// through the real import so the bytes are eukhe's own.
fn import_fixture(dir: &Path) -> PathBuf {
  let legacy = write_legacy_fixture(dir);
  let storage = dir.join("readfix");
  std::thread::scope(|scope| {
    scope
      .spawn(|| {
        crate::public_command::current_thread_runtime()
          .expect("runtime")
          .block_on(eukhe_core::storage::import_legacy_session(
            &legacy,
            &storage,
            &BACKGROUND_CONTEXT,
          ))
      })
      .join()
      .expect("the import thread")
  })
  .expect("import the fixture");
  storage
}

/// Every line parses alone, carries no embedded newline, and is the
/// compact form of its own value (jq and fx round-trip it).
fn assert_jsonl(lines: &[String]) -> Vec<Value> {
  lines
    .iter()
    .map(|line| {
      assert!(!line.contains('\n'), "line {line:?} spans rows");
      let value: Value = serde_json::from_str(line).expect("every line is one JSON object");
      assert_eq!(
        serde_json::to_string(&value).expect("re-serialize"),
        *line,
        "line {line:?} is not compact"
      );
      value
    })
    .collect()
}

#[test]
fn messages_lines_are_attach_shaped_and_ordered() {
  let dir = TempDir::new().expect("temp dir");
  let runtime = command_runtime().expect("runtime");
  let location = SessionLocation::Durable(import_fixture(dir.path()));
  let lines = message_lines(&runtime, &location, None).expect("message lines");
  assert_eq!(lines.len(), 3, "{lines:?}");
  let parsed = assert_jsonl(&lines);
  assert_eq!(parsed[0]["role"], "user");
  assert_eq!(parsed[0]["content"], "hi");
  assert_eq!(parsed[0]["timestamp"], 0);
  assert_eq!(parsed[1]["role"], "assistant");
  assert_eq!(parsed[1]["content"][0]["text"], "hello");
  assert_eq!(parsed[1]["content"][1]["type"], "toolCall");
  assert_eq!(parsed[2]["role"], "toolResult");
  assert_eq!(parsed[2]["toolCallId"], "call-1");
  // The golden user line, exactly as the wire carries it.
  assert_eq!(lines[0], r#"{"role":"user","content":"hi","timestamp":0}"#);
}

#[test]
fn messages_limit_keeps_the_first_lines() {
  let dir = TempDir::new().expect("temp dir");
  let runtime = command_runtime().expect("runtime");
  let location = SessionLocation::Durable(import_fixture(dir.path()));
  let lines = message_lines(&runtime, &location, Some(1)).expect("message lines");
  assert_eq!(lines.len(), 1);
  assert_eq!(lines[0], r#"{"role":"user","content":"hi","timestamp":0}"#);
}

#[test]
fn event_lines_are_entry_records_in_append_order() {
  let dir = TempDir::new().expect("temp dir");
  let runtime = command_runtime().expect("runtime");
  let location = SessionLocation::Durable(import_fixture(dir.path()));
  let (lines, last) = event_lines(&runtime, &location, None, None).expect("event lines");
  assert_eq!(lines.len(), 3, "{lines:?}");
  let parsed = assert_jsonl(&lines);
  assert_eq!(
    parsed
      .iter()
      .map(|row| row["kind"].clone())
      .collect::<Vec<_>>(),
    [
      json!("pi.user"),
      json!("pi.assistant"),
      json!("pi.tool-result")
    ],
  );
  // Entry ids are append order: strictly ascending.
  let ids: Vec<u64> = parsed
    .iter()
    .map(|row| row["id"].as_u64().expect("numeric entry id"))
    .collect();
  assert!(
    ids.windows(2).all(|pair| pair[0] < pair[1]),
    "ids ascend: {ids:?}"
  );
  assert_eq!(last, ids[2]);
  // The record names its conversation and carries the entry's model
  // messages, the shape the state tree's entry nodes reference.
  for row in &parsed {
    assert!(row["conversationId"].is_u64(), "{row}");
  }
  assert_eq!(parsed[0]["model"][0]["role"], "user");
  assert_eq!(parsed[1]["model"][0]["role"], "assistant");
}

#[test]
fn event_lines_slice_from_and_limit() {
  let dir = TempDir::new().expect("temp dir");
  let runtime = command_runtime().expect("runtime");
  let location = SessionLocation::Durable(import_fixture(dir.path()));
  let (all, _) = event_lines(&runtime, &location, None, None).expect("event lines");
  let ids: Vec<u64> = assert_jsonl(&all)
    .iter()
    .map(|row| row["id"].as_u64().expect("numeric entry id"))
    .collect();
  let (tail, last) =
    event_lines(&runtime, &location, Some(ids[1]), None).expect("event lines from");
  assert_eq!(assert_jsonl(&tail).len(), 2);
  assert_eq!(last, ids[2]);
  let (head, _) = event_lines(&runtime, &location, None, Some(2)).expect("limited event lines");
  assert_eq!(head, all[..2]);
  let (none, last) =
    event_lines(&runtime, &location, Some(ids[2] + 1), None).expect("past the end");
  assert_eq!(none, [] as [std::string::String; 0]);
  assert_eq!(last, 0);
}

#[test]
fn parse_rejects_bad_flags_and_missing_selectors() {
  let name = "events";
  assert!(parse_read_command(name, USAGE_EVENTS, &[], true, true).is_err());
  let error = parse_read_command(name, USAGE_EVENTS, &strings(&["--bogus", "s"]), true, true)
    .expect_err("unknown option");
  assert!(error.to_string().contains("Unknown events option"));
  let error = parse_read_command(
    name,
    USAGE_EVENTS,
    &strings(&["s", "--from", "x"]),
    true,
    true,
  )
  .expect_err("bad from");
  assert!(error.to_string().contains("invalid entry id"));
  let error = parse_read_command(
    name,
    USAGE_EVENTS,
    &strings(&["s", "--limit", "x"]),
    true,
    true,
  )
  .expect_err("bad limit");
  assert!(error.to_string().contains("invalid limit"));
  let error = parse_read_command(
    "messages",
    USAGE_MESSAGES,
    &strings(&["--follow", "s"]),
    false,
    false,
  )
  .expect_err("messages has no follow");
  assert!(error.to_string().contains("Unknown messages option"));
  let parsed = parse_read_command(
    name,
    USAGE_EVENTS,
    &strings(&["s", "--from", "2", "--limit", "3", "--follow", "--json"]),
    true,
    true,
  )
  .expect("parse");
  assert_eq!(
    parsed,
    ReadCommand {
      selector: "s".to_string(),
      from: Some(2),
      limit: Some(3),
      follow: true,
      json: true,
    }
  );
}

#[test]
fn missing_path_selector_names_the_file() {
  let dir = TempDir::new().expect("temp dir");
  let missing = dir.path().join("gone.jsonl");
  let runtime = command_runtime().expect("runtime");
  let error = resolve_location(&runtime, missing.to_str().expect("utf8 temp path"))
    .expect_err("missing file");
  assert!(error.to_string().contains("File not found"), "{error}");
}

fn with_agent_dir<T>(agent_dir: &Path, body: impl FnOnce() -> T) -> T {
  let _guard = crate::config::env_lock();
  let previous = std::env::var_os(crate::config::ENV_AGENT_DIR);
  std::env::set_var(crate::config::ENV_AGENT_DIR, agent_dir);
  let result = body();
  match previous {
    Some(value) => std::env::set_var(crate::config::ENV_AGENT_DIR, value),
    None => std::env::remove_var(crate::config::ENV_AGENT_DIR),
  }
  result
}

/// An id no stored session matches fails without printing lines.
#[test]
fn unknown_selector_fails_cleanly() {
  let dir = TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(agent_dir.join("sessions")).expect("sessions dir");
  with_agent_dir(&agent_dir, || {
    let runtime = command_runtime().expect("runtime");
    let error =
      resolve_location(&runtime, "00000000-0000-7ace-e000-000000000000").expect_err("unknown id");
    assert!(
      error.to_string().contains("No session found matching"),
      "{error}"
    );
  });
}

/// An imported fixture resolves by its session id through the sessions
/// root, and its transcript reads through the resolved location.
#[test]
fn session_id_selector_resolves_through_the_sessions_root() {
  let dir = TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let sessions = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions).expect("sessions dir");
  import_fixture(&sessions);
  with_agent_dir(&agent_dir, || {
    let runtime = command_runtime().expect("runtime");
    let location =
      resolve_location(&runtime, "readfix").expect("the fixture's session id resolves");
    let lines = message_lines(&runtime, &location, None).expect("message lines");
    assert_eq!(lines.len(), 3);
  });
}

#[test]
fn follow_starts_at_the_requested_id_until_an_entry_is_printed() -> Result<()> {
  let command = parse_read_command(
    "events",
    USAGE_EVENTS,
    &["s", "--follow", "--from", "8", "--limit", "0"].map(str::to_owned),
    true,
    true,
  )?;
  let start = FollowCursor::new(&command, None, 0, 0).start;
  assert!(!(start, Bound::Unbounded).contains(&7));
  assert!((start, Bound::Unbounded).contains(&8));
  let start = FollowCursor::new(&command, None, 1, u64::MAX).start;
  assert!(!(start, Bound::Unbounded).contains(&u64::MAX));
  Ok(())
}

#[tokio::test]
async fn follow_emits_live_commits_once_in_append_order() -> Result<()> {
  use std::sync::Arc;

  use eukhe_ai::models::{create_models, CreateModelsOptions};
  use eukhe_durable::harness::registry::create_registry;
  use eukhe_durable::harness::types::HarnessOptions;
  use eukhe_durable::harness::{Harness, RootOptions};
  use eukhe_durable::storage::jsonl::{open_native_jsonl_storage, JsonlStorageOptions};
  use eukhe_durable::types::EntryDraft;

  let dir = tempfile::tempdir()?;
  let location = SessionLocation::Durable(dir.path().to_owned());
  let cx = &BACKGROUND_CONTEXT;
  let storage = open_native_jsonl_storage(
    dir.path().to_str().context("temporary path is not UTF-8")?,
    cx,
    JsonlStorageOptions::default(),
  )
  .await?;
  let options = HarnessOptions::new(
    create_models(CreateModelsOptions::default()),
    Arc::new(create_registry()),
  );
  let harness = Harness::open(Arc::new(storage), options, cx).await?;
  let root = harness.root(RootOptions::default(), cx).await?;
  let id = root.id();
  let append = || {
    root.commit(
      move |tx| async move { Ok(tx.append_entry(id, EntryDraft::new("test.event")).await?.id) },
      cx,
    )
  };
  let old = append().await?;
  let start = old.get().checked_add(1).context("no next id")?;
  let command = ReadCommand {
    selector: dir.path().display().to_string(),
    from: Some(start),
    limit: Some(0),
    follow: true,
    json: true,
  };
  let generation = JsonlGeneration::current(dir.path()).await?;
  let mut cursor = FollowCursor::new(&command, generation, 0, 0);
  assert_eq!(cursor.poll(&location).await?, Vec::new());
  let first = append().await?;
  let second = append().await?;
  let batch = cursor.poll(&location).await?;
  assert_eq!(
    batch.iter().map(|entry| entry.id).collect::<Vec<_>>(),
    [first, second]
  );
  assert_eq!(cursor.poll(&location).await?, Vec::new());
  let third = append().await?;
  let batch = cursor.poll(&location).await?;
  assert_eq!(
    batch.iter().map(|entry| entry.id).collect::<Vec<_>>(),
    [third]
  );
  harness.close(cx).await?;
  Ok(())
}
