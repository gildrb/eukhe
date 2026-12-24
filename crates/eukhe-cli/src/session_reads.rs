use std::path::PathBuf;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::durable::{
  read_main_transcript, resolve_session, ResolvedListing, SessionLocation,
};
use eukhe_core::session::discovery::looks_like_session_path;
use eukhe_durable::types::EntryRecord;

use crate::public_command::usage_error;
use eukhe_daemon::worker::durable_host::wire_messages::transcript_messages;

const FOLLOW_POLL: Duration = Duration::from_millis(500);

const USAGE_MESSAGES: &str = "Usage: eukhe messages <session> [--limit <N>] [--json]";
const USAGE_EVENTS: &str =
  "Usage: eukhe events <session> [--from <ID>] [--limit <N>] [--follow] [--json]";

#[derive(Debug, Clone, PartialEq, Eq)]
struct ReadCommand {
  selector: String,
  from: Option<u64>,
  limit: Option<u64>,
  follow: bool,
  json: bool,
}

fn parse_read_command(
  name: &str,
  usage: &str,
  args: &[String],
  from_flag: bool,
  follow_flag: bool,
) -> Result<ReadCommand> {
  let unknown = |arg: &str| usage_error(format!("Unknown {name} option: {arg}\n\n{usage}"));
  let mut command = ReadCommand {
    selector: String::new(),
    from: None,
    limit: None,
    follow: false,
    json: false,
  };
  let mut index = 0;
  while index < args.len() {
    let arg = args[index].as_str();
    index += 1;
    match arg {
      "--json" => command.json = true,
      "--limit" => {
        let value = args
          .get(index)
          .ok_or_else(|| usage_error("--limit requires a number"))?;
        index += 1;
        command.limit =
          Some(value.parse().map_err(|_| {
            usage_error(format!("invalid limit: {value} (--limit takes a number)"))
          })?);
      }
      "--from" if from_flag => {
        let value = args
          .get(index)
          .ok_or_else(|| usage_error("--from requires an entry id"))?;
        index += 1;
        command.from = Some(value.parse().map_err(|_| {
          usage_error(format!("invalid entry id: {value} (--from takes a number)"))
        })?);
      }
      "--follow" if follow_flag => command.follow = true,
      _ if arg.starts_with('-') => return Err(unknown(arg)),
      _ if command.selector.is_empty() => command.selector = arg.to_string(),
      _ => return Err(unknown(arg)),
    }
  }
  if command.selector.is_empty() {
    return Err(usage_error(format!("Missing session selector.\n\n{usage}")));
  }
  Ok(command)
}

pub(crate) fn run_messages_command(args: &[String]) -> i32 {
  run_read_command(
    "messages",
    USAGE_MESSAGES,
    args,
    false,
    false,
    print_message_lines,
  )
}

pub(crate) fn run_events_command(args: &[String]) -> i32 {
  run_read_command("events", USAGE_EVENTS, args, true, true, print_event_lines)
}

fn run_read_command(
  name: &str,
  usage: &str,
  args: &[String],
  from_flag: bool,
  follow_flag: bool,
  print: fn(&ReadCommand) -> Result<()>,
) -> i32 {
  let json = crate::public_command::wants_json(args);
  let command = match parse_read_command(name, usage, args, from_flag, follow_flag) {
    Ok(command) => command,
    Err(error) => return crate::json_out::report_failure(&error, json),
  };
  match print(&command) {
    Ok(()) => 0,
    Err(error) => crate::json_out::report_failure(&error, command.json),
  }
}

fn print_message_lines(command: &ReadCommand) -> Result<()> {
  let runtime = command_runtime()?;
  let location = resolve_location(&runtime, &command.selector)?;
  for line in message_lines(&runtime, &location, command.limit)? {
    println!("{line}");
  }
  Ok(())
}

fn print_event_lines(command: &ReadCommand) -> Result<()> {
  let runtime = command_runtime()?;
  let location = resolve_location(&runtime, &command.selector)?;
  let (lines, mut printed) = event_lines(&runtime, &location, command.from, command.limit)?;
  for line in &lines {
    println!("{line}");
  }
  if !command.follow {
    return Ok(());
  }
  loop {
    std::thread::sleep(FOLLOW_POLL);
    for entry in transcript_entries(&runtime, &location)? {
      if entry.id.get() <= printed {
        continue;
      }
      println!("{}", entry_line(&entry)?);
      printed = entry.id.get();
    }
  }
}

fn command_runtime() -> Result<tokio::runtime::Runtime> {
  crate::public_command::current_thread_runtime().map_err(|error| anyhow!("{error}"))
}

fn limit_take(limit: Option<u64>) -> usize {
  limit.map_or(usize::MAX, |limit| {
    usize::try_from(limit).unwrap_or(usize::MAX)
  })
}

fn message_lines(
  runtime: &tokio::runtime::Runtime,
  location: &SessionLocation,
  limit: Option<u64>,
) -> Result<Vec<String>> {
  let entries = transcript_entries(runtime, location)?;
  transcript_messages(&entries)
    .into_iter()
    .take(limit_take(limit))
    .map(|message| crate::json_out::json_line(&message))
    .collect()
}

fn event_lines(
  runtime: &tokio::runtime::Runtime,
  location: &SessionLocation,
  from: Option<u64>,
  limit: Option<u64>,
) -> Result<(Vec<String>, u64)> {
  let entries = transcript_entries(runtime, location)?;
  let mut lines = Vec::new();
  let mut last = 0;
  for entry in entries
    .iter()
    .filter(|entry| from.is_none_or(|from| entry.id.get() >= from))
    .take(limit_take(limit))
  {
    lines.push(entry_line(entry)?);
    last = entry.id.get();
  }
  Ok((lines, last))
}

fn entry_line(entry: &EntryRecord) -> Result<String> {
  crate::json_out::json_line(entry)
}

fn transcript_entries(
  runtime: &tokio::runtime::Runtime,
  location: &SessionLocation,
) -> Result<Vec<EntryRecord>> {
  runtime.block_on(async {
    read_main_transcript(location, &BACKGROUND_CONTEXT)
      .await
      .map(|transcript| transcript.entries)
      .map_err(|error| anyhow!("{error:#}"))
  })
}

fn resolve_location(runtime: &tokio::runtime::Runtime, selector: &str) -> Result<SessionLocation> {
  if looks_like_session_path(selector) {
    let path = absolute(selector);
    if !path.exists() {
      return Err(anyhow!("File not found: {}", path.display()));
    }
    return Ok(SessionLocation::from_path(path));
  }
  let agent_dir = crate::config::get_agent_dir();
  let home = eukhe_types::platform::home_dir().context("HOME is not set")?;
  let settings = eukhe_core::settings::SettingsManager::create(&home, &agent_dir);
  let sessions_dir = eukhe_core::settings::resolve_session_dir(None, &settings, &agent_dir)
    .map_err(|error| anyhow!("{error:#}"))?
    .path;
  let cwd = std::env::current_dir().context("the working directory does not read")?;
  match runtime
    .block_on(resolve_session(
      selector,
      &cwd,
      &sessions_dir,
      &BACKGROUND_CONTEXT,
    ))
    .map_err(|error| anyhow!("{error:#}"))?
  {
    ResolvedListing::Path(location) => Ok(location),
    ResolvedListing::Local(listing) | ResolvedListing::Global(listing) => Ok(listing.location),
  }
}

fn absolute(selector: &str) -> PathBuf {
  let path = crate::config::expand_tilde_path(selector);
  if path.is_absolute() {
    return path;
  }
  std::env::current_dir()
    .unwrap_or_else(|_| PathBuf::from("."))
    .join(path)
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::path::Path;

  use serde_json::{json, Value};
  use tempfile::TempDir;

  const HEADER: &str = r#"{"type":"session","version":3,"id":"readfix","timestamp":"2026-01-01T00:00:00.000Z","cwd":"/tmp"}"#;
  const USER_ROW: &str = r#"{"type":"message","id":"m0u","parentId":"info","timestamp":"2026-01-01T00:00:00.000Z","message":{"role":"user","content":"hi","timestamp":0}}"#;
  const ASSISTANT_ROW: &str = r#"{"type":"message","id":"m0a","parentId":"m0u","timestamp":"2026-01-01T00:00:00.000Z","message":{"role":"assistant","content":[{"type":"text","text":"hello"},{"type":"toolCall","id":"call-1","name":"bash","arguments":{"cmd":"ls"}}],"api":"openai-completions","provider":"battery","model":"mock-1","usage":{"input":1,"output":1,"cacheRead":0,"cacheWrite":0,"totalTokens":2,"cost":{"input":0.0,"output":0.0,"cacheRead":0.0,"cacheWrite":0.0,"total":0.0}},"stopReason":"toolUse","timestamp":1}}"#;
  const TOOL_RESULT_ROW: &str = r#"{"type":"message","id":"m0t","parentId":"m0a","timestamp":"2026-01-01T00:00:00.000Z","message":{"role":"toolResult","toolCallId":"call-1","toolName":"bash","content":[{"type":"text","text":"out"}],"isError":false,"timestamp":2}}"#;

  fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
  }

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

  fn import_fixture(dir: &Path) -> PathBuf {
    let legacy = write_legacy_fixture(dir);
    let storage = dir.join("readfix");
    std::thread::scope(|scope| {
      scope
        .spawn(|| {
          crate::public_command::current_thread_runtime()
            .expect("runtime")
            .block_on(eukhe_core::durable::import_legacy_session(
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
    let ids: Vec<u64> = parsed
      .iter()
      .map(|row| row["id"].as_u64().expect("numeric entry id"))
      .collect();
    assert!(
      ids.windows(2).all(|pair| pair[0] < pair[1]),
      "ids ascend: {ids:?}"
    );
    assert_eq!(last, ids[2]);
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

  #[test]
  fn unknown_selector_fails_cleanly() {
    let dir = TempDir::new().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    std::fs::create_dir_all(agent_dir.join("sessions")).expect("sessions dir");
    std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent_dir);
    let runtime = command_runtime().expect("runtime");
    let error =
      resolve_location(&runtime, "00000000-0000-7ace-e000-000000000000").expect_err("unknown id");
    assert!(
      error.to_string().contains("No session found matching"),
      "{error}"
    );
  }

  #[test]
  fn session_id_selector_resolves_through_the_sessions_root() {
    let dir = TempDir::new().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    let sessions = agent_dir.join("sessions");
    std::fs::create_dir_all(&sessions).expect("sessions dir");
    import_fixture(&sessions);
    std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent_dir);
    let runtime = command_runtime().expect("runtime");
    let location =
      resolve_location(&runtime, "readfix").expect("the fixture's session id resolves");
    let lines = message_lines(&runtime, &location, None).expect("message lines");
    assert_eq!(lines.len(), 3);
  }
}
