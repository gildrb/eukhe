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

/// How long `events --follow` waits between reads of the storage.
const FOLLOW_POLL: Duration = Duration::from_millis(500);

const USAGE_MESSAGES: &str = "Usage: eukhe messages <session> [--limit <N>] [--json]";
const USAGE_EVENTS: &str =
  "Usage: eukhe events <session> [--from <ID>] [--limit <N>] [--follow] [--json]";

/// The parsed invocation of one read command.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReadCommand {
  selector: String,
  /// `events --from <id>`: the first entry id the lines may carry.
  from: Option<u64>,
  /// `--limit <n>`: at most this many lines.
  limit: Option<u64>,
  /// `events --follow`: keep printing appended entries until Ctrl-C.
  follow: bool,
  /// `--json`: a failure reports through the one-line JSON error
  /// document on stderr (stdout keeps the lines it already printed).
  json: bool,
}

/// Parse one read command's arguments. `from`/`follow` name the flags the
/// command accepts (`messages` has neither).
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

/// `eukhe messages <session>`: the process exit code.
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

/// `eukhe events <session>`: the process exit code.
pub(crate) fn run_events_command(args: &[String]) -> i32 {
  run_read_command("events", USAGE_EVENTS, args, true, true, print_event_lines)
}

/// The one runner behind both commands: parse, print the lines, and map a
/// failure to the exit code through the command's error format. A parse
/// failure honors a `--json` before it, like the router's own usage
/// errors.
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

/// Print `eukhe messages`' lines: the session's transcript mapped like the
/// daemon's attach snapshot, `--limit` lines at most.
fn print_message_lines(command: &ReadCommand) -> Result<()> {
  let runtime = command_runtime()?;
  let location = resolve_location(&runtime, &command.selector)?;
  for line in message_lines(&runtime, &location, command.limit)? {
    println!("{line}");
  }
  Ok(())
}

/// Print `eukhe events`' lines: the session's recorded entries in append
/// order, then, with `--follow`, each entry the session appends, until
/// Ctrl-C.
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

/// The one current-thread runtime a read command's storage reads run on.
fn command_runtime() -> Result<tokio::runtime::Runtime> {
  crate::public_command::current_thread_runtime().map_err(|error| anyhow!("{error}"))
}

/// `--limit <n>` as an iterator take: at most `n` lines, unbounded
/// without the flag.
fn limit_take(limit: Option<u64>) -> usize {
  limit.map_or(usize::MAX, |limit| {
    usize::try_from(limit).unwrap_or(usize::MAX)
  })
}

/// The transcript as attach-shaped jsonl lines, oldest first, `--limit`
/// lines at most.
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

/// The recorded entries as jsonl lines in append order (ids ascending),
/// from `from` on, `--limit` lines at most; also the last line's entry id
/// (0 without lines), where `--follow` resumes.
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

/// One entry record as its compact jsonl line.
fn entry_line(entry: &EntryRecord) -> Result<String> {
  crate::json_out::json_line(entry)
}

/// The main conversation's recorded entries, oldest first, read through a
/// view that never writes (the session may be open in another process).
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

/// The `SessionLocation` a selector names: a path (a durable storage
/// directory or a legacy `<id>.jsonl` file) as-is, else the saved session
/// the id matches in the sessions root (local-first, exact before
/// partial).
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

/// `selector` against the process's working directory, tilde expanded.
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
