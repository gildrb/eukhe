//! `eukhe messages <session>` and `eukhe events <session>`: a saved
//! session's transcript and recorded events, one compact JSON object per
//! line on stdout (jsonl: every line parses alone, a TTY gets the same
//! lines as a pipe). Both read the durable storage through the read-only
//! view the session listing uses, so the session may be open elsewhere and
//! no daemon is needed. `messages` maps the shown entries exactly like the
//! daemon's attach snapshot (`transcript_messages`), so the lines are the
//! wire `AgentMessage` rows; `events` prints every recorded entry record in
//! append order.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::durable::{
    read_main_transcript, resolve_session, ResolvedListing, SessionLocation,
};
use eukhe_core::session::discovery::looks_like_session_path;
use eukhe_durable::types::EntryRecord;

use crate::public_command::{exit_code_for, usage_error, UsageError};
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
                let value = args
                    .get(index)
                    .ok_or_else(|| usage_error("--limit requires a number"))?;
                index += 1;
                command.limit = Some(value.parse().map_err(|_| {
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
            "--follow" | "--from" => return Err(unknown(arg)),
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
    let json = wants_json(args);
    let command = match parse_read_command(name, usage, args, from_flag, follow_flag) {
        Ok(command) => command,
        Err(error) => return report(&error, json),
    };
    match print(&command) {
        Ok(()) => 0,
        Err(error) => report(&error, command.json),
    }
}

/// Whether the invocation asked for the machine error format: a `--json`
/// before the `--` handoff.
fn wants_json(args: &[String]) -> bool {
    args.iter()
        .take_while(|arg| arg.as_str() != "--")
        .any(|arg| arg == "--json")
}

/// The error report for one failure: the human `Error:` line, or the
/// one-line JSON error document on stderr for a `--json` run. The value is
/// the process exit code (`2` for a shaped argument error, `1` otherwise).
fn report(error: &anyhow::Error, json: bool) -> i32 {
    if json {
        let reason = if error.downcast_ref::<UsageError>().is_some() {
            "invalid_arguments"
        } else {
            "api_error"
        };
        crate::json_out::print_json_error("error", reason, &error.to_string());
    } else {
        eprintln!("Error: {error:#}");
    }
    exit_code_for(error)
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
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| anyhow!("{error}"))
}

/// The transcript as attach-shaped jsonl lines, oldest first, `--limit`
/// lines at most.
fn message_lines(
    runtime: &tokio::runtime::Runtime,
    location: &SessionLocation,
    limit: Option<u64>,
) -> Result<Vec<String>> {
    let entries = transcript_entries(runtime, location)?;
    let take = limit.map_or(usize::MAX, |limit| {
        usize::try_from(limit).unwrap_or(usize::MAX)
    });
    transcript_messages(&entries)
        .into_iter()
        .take(take)
        .map(|message| crate::json_out::json_line(&message).map_err(anyhow::Error::msg))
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
    {
        if limit.is_some_and(|limit| lines.len() as u64 >= limit) {
            break;
        }
        lines.push(entry_line(entry)?);
        last = entry.id.get();
    }
    Ok((lines, last))
}

/// One entry record as its compact jsonl line.
fn entry_line(entry: &EntryRecord) -> Result<String> {
    crate::json_out::json_line(entry).map_err(anyhow::Error::msg)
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
mod tests {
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
                    tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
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

    /// Every line parses alone, carries no embedded newline, and is the
    /// compact form of its own value (jq and fx round-trip it).
    fn assert_jsonl(lines: &[String]) -> Vec<Value> {
        lines
            .iter()
            .map(|line| {
                assert!(!line.contains('\n'), "line {line:?} spans rows");
                let value: Value =
                    serde_json::from_str(line).expect("every line is one JSON object");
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
        let (head, _) =
            event_lines(&runtime, &location, None, Some(2)).expect("limited event lines");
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

    /// An id no stored session matches fails without printing lines.
    #[test]
    fn unknown_selector_fails_cleanly() {
        let dir = TempDir::new().expect("temp dir");
        let agent_dir = dir.path().join("agent");
        std::fs::create_dir_all(agent_dir.join("sessions")).expect("sessions dir");
        // Nextest runs one process per test, so the env write races no
        // other test of this crate.
        std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent_dir);
        let runtime = command_runtime().expect("runtime");
        let error = resolve_location(&runtime, "00000000-0000-7ace-e000-000000000000")
            .expect_err("unknown id");
        assert!(
            error.to_string().contains("No session found matching"),
            "{error}"
        );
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
        // Nextest runs one process per test, so the env write races no
        // other test of this crate.
        std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent_dir);
        let runtime = command_runtime().expect("runtime");
        let location =
            resolve_location(&runtime, "readfix").expect("the fixture's session id resolves");
        let lines = message_lines(&runtime, &location, None).expect("message lines");
        assert_eq!(lines.len(), 3);
    }
}
