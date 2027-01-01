use std::ops::{Bound, RangeBounds};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::storage::history::discovery::looks_like_session_path;
use eukhe_core::storage::{
  read_main_transcript, resolve_session, ResolvedListing, SessionLocation, SESSION_DOC,
};
use eukhe_durable::storage::jsonl::JsonlGeneration;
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
        let Some(value) = args.get(index) else {
          return Err(::core::convert::Into::into(usage_error(
            "--limit requires a number",
          )));
        };
        index += 1;
        command.limit =
          Some(value.parse().map_err(|_| {
            usage_error(format!("invalid limit: {value} (--limit takes a number)"))
          })?);
      }
      "--from" if from_flag => {
        let Some(value) = args.get(index) else {
          return Err(::core::convert::Into::into(usage_error(
            "--from requires an entry id",
          )));
        };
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
  print(&command).map_or_else(
    |error| crate::json_out::report_failure(&error, command.json),
    |()| 0,
  )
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
  let generation = if command.follow {
    runtime.block_on(JsonlGeneration::current(&location.storage_dir()))?
  } else {
    None
  };
  let (lines, last) = event_lines(&runtime, &location, command.from, command.limit)?;
  let mut cursor = FollowCursor::new(command, generation, lines.len(), last);
  for line in lines {
    println!("{line}");
  }
  if !command.follow {
    return Ok(());
  }
  loop {
    std::thread::sleep(FOLLOW_POLL);
    for entry in runtime.block_on(cursor.poll(&location))? {
      println!("{}", entry_line(&entry)?);
    }
  }
}

struct FollowCursor {
  start: Bound<u64>,
  generation: Option<JsonlGeneration>,
}

impl FollowCursor {
  fn new(
    command: &ReadCommand,
    generation: Option<JsonlGeneration>,
    count: usize,
    last: u64,
  ) -> Self {
    Self {
      start: if count == 0 {
        command.from.map_or(Bound::Unbounded, Bound::Included)
      } else {
        Bound::Excluded(last)
      },
      generation: generation.filter(|_| count < limit_take(command.limit)),
    }
  }

  async fn poll(&mut self, location: &SessionLocation) -> Result<Vec<EntryRecord>> {
    if let Some(previous) = &self.generation {
      let current = JsonlGeneration::current(&location.storage_dir()).await?;
      if current.as_ref() == Some(previous) {
        return Ok(Vec::new());
      }
    }
    let mut entries = Vec::new();
    let mut start = self.start;
    let (_, _, generation) = location
      .read_main_with_document(&SESSION_DOC, &BACKGROUND_CONTEXT, |entry| {
        if (start, Bound::Unbounded).contains(&entry.id.get()) {
          start = Bound::Excluded(entry.id.get());
          entries.push(entry);
        }
        true
      })
      .await
      .map_err(|error| anyhow!("{error:#}"))?;
    self.start = start;
    self.generation = Some(generation);
    Ok(entries)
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
    last = last.max(entry.id.get());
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
    let location = SessionLocation::from_path(path);
    return location
      .saved()?
      .ok_or_else(|| anyhow!("File not found: {}", location.path().display()));
  }
  let agent_dir = crate::config::get_agent_dir();
  let home = eukhe_platform::home_dir().context("HOME is not set")?;
  let settings = eukhe_core::resources::settings::SettingsManager::create(&home, &agent_dir);
  let sessions_dir =
    eukhe_core::resources::settings::resolve_session_dir(None, &settings, &agent_dir)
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
#[path = "session_reads_tests.rs"]
mod tests;
