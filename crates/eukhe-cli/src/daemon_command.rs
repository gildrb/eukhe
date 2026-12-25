use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use eukhe_client::daemon_client::{
  is_connect_failure, is_daemon_timeout, is_foreign_daemon, DaemonClient, DaemonClientEvent,
  DEFAULT_REQUEST_TIMEOUT_MS,
};
use eukhe_types::daemon::{
  DaemonCommand, DaemonProtocolInfo, DaemonResponse, StateRewindPlanReply, StateTreeEffect,
  StateTreeNode, StateTreeOp, StateTreeRecord, StateTreeReply, StateTreeSnapshot, StopOutcome,
  DAEMON_PROTOCOL_VERSION,
};
use eukhe_types::effects::{
  ledger_text, EffectResolution, RanEffect, RanEffectsReply, ResolvedEffectReply, UnknownEffect,
  UnknownEffectsReply,
};
use serde::Deserialize as _;
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::daemon_session_list::{
  format_session_list_table, get_session_summaries, live_session_summary,
  matches_session_id_suffix, string_field,
};
use crate::public_command::usage_error;

/// Parsed arguments for one daemon client command.
#[derive(Debug)]
struct ParsedDaemonCommand {
  socket_path: PathBuf,
  json: bool,
  positionals: Vec<String>,
  /// `--help`/`-h` becomes the internal no-op `help` command, exactly like
  /// the TS `runDaemonClientCommand` fallthrough. The public router
  /// intercepts help requests before this layer.
  help: bool,
}

type DaemonHandler = fn(&mut Daemon, &[String], bool) -> Result<()>;
type NamedDaemonHandler = (&'static str, DaemonHandler);

const DAEMON_HANDLERS: [NamedDaemonHandler; 6] = [
  ("kill", run_kill),
  ("rename", run_rename),
  ("state", run_state),
  ("effects", run_effects),
  ("send", run_send),
  ("cron", run_cron),
];

/// Run one internal daemon command. Errors are printed by the public command
/// router exactly like the `handleDaemonCommand` catch in the TS CLI —
/// except a `--json` run, which prints the one-line JSON error document
/// itself (stderr only, stdout untouched) and returns its exit code.
pub(crate) fn run_daemon_command(command: &str, args: &[String]) -> Result<Option<i32>> {
  let parsed = parse_daemon_command(command, args)?;
  if parsed.help {
    return Ok(None);
  }
  let args = &parsed.positionals;
  let json = parsed.json;
  let result = Daemon::connect(&parsed.socket_path).and_then(|mut client| {
    if matches!(command, "list" | "sessions") {
      return run_list(&mut client, command, args, json);
    }
    let Some(&(_, handler)) = DAEMON_HANDLERS.iter().find(|(name, _)| *name == command) else {
      bail!("Unknown daemon command: {command}");
    };
    handler(&mut client, args, json)
  });
  if let Err(error) = result {
    return if json {
      Ok(Some(crate::json_out::report_failure(&error, true)))
    } else {
      Err(error)
    };
  }
  Ok(None)
}

/// The CLI's hello budget: TS `waitForHello` waits 3s; 15s lets daemons busy
/// loading large sessions still greet.
pub(crate) const HELLO_TIMEOUT_MS: u64 = 15_000;

/// A daemon connection for the synchronous commands: requests block on the
/// connection's own current-thread runtime.
struct Daemon {
  runtime: tokio::runtime::Runtime,
  client: DaemonClient,
  events: UnboundedReceiver<DaemonClientEvent>,
}

impl Daemon {
  fn connect(socket_path: &Path) -> Result<Self> {
    let runtime = crate::public_command::current_thread_runtime()?;
    let (client, events) = runtime
      .block_on(DaemonClient::connect_probe(socket_path, HELLO_TIMEOUT_MS))
      .map_err(|error| connect_error(error, socket_path))?;
    Ok(Self {
      runtime,
      client,
      events,
    })
  }

  /// `requireSuccess`: surface the daemon's error text before rendering.
  fn request(&mut self, command: DaemonCommand) -> Result<DaemonResponse> {
    let response = self.runtime.block_on(request(
      &self.client,
      &mut self.events,
      command,
      DEFAULT_REQUEST_TIMEOUT_MS,
    ))?;
    if !response.success {
      bail!(response.error.unwrap_or_default());
    }
    Ok(response)
  }

  fn data(&mut self, command: DaemonCommand) -> Result<Value> {
    Ok(self.request(command)?.data.unwrap_or(Value::Null))
  }

  /// Most commands emit the raw payload in JSON mode, without interpreting it.
  fn render(
    &mut self,
    command: DaemonCommand,
    json: bool,
    text: impl FnOnce(Value) -> Result<()>,
  ) -> Result<()> {
    self
      .data(command)
      .and_then(|data| if json { print_json(&data) } else { text(data) })
  }

  /// Both schedule changes use the daemon's job id if present; JSON
  /// still prints the untouched reply.
  fn render_job(
    &mut self,
    command: DaemonCommand,
    json: bool,
    fallback: &str,
    text: impl FnOnce(&str, &Value),
  ) -> Result<()> {
    self.render(command, json, |data| {
      string_field(&data, "job.id").map_or_else(|| println!("{fallback}"), |id| text(id, &data));
      Ok(())
    })
  }
}

/// A [`DaemonClient::connect_probe`] failure in the CLI's words: Node's
/// `connect` text for an unreachable socket, and the daemon log path on
/// every endpoint failure.
pub(crate) fn connect_error(error: anyhow::Error, socket_path: &Path) -> anyhow::Error {
  if is_daemon_timeout(&error) {
    return anyhow!(
      "{error} Daemon log: {}.",
      daemon_log_path(socket_path).display()
    );
  }
  if is_connect_failure(&error) {
    let detail = error
      .chain()
      .find_map(|cause| cause.downcast_ref::<std::io::Error>())
      .map_or_else(
        || error.root_cause().to_string(),
        |io_error| node_connect_error(io_error, socket_path),
      );
    return anyhow!(
            "Failed to connect to the Eukhe daemon: {detail}. {}\n\nStart a session so a daemon is running, or point --daemon-socket at the running one:\n    eukhe",
            endpoint_details(socket_path)
        );
  }
  if is_foreign_daemon(&error) {
    return error;
  }
  closed_error(None, socket_path)
}

/// One request in the CLI's words: daemons older than this protocol are
/// refused before sending, and timeouts and closes name the command, the
/// daemon's closing reason, and the daemon log.
pub(crate) async fn request(
  client: &DaemonClient,
  events: &mut UnboundedReceiver<DaemonClientEvent>,
  command: DaemonCommand,
  timeout_ms: u64,
) -> Result<DaemonResponse> {
  let command_type = command.wire_name();
  let Some(protocol) = client
    .hello()
    .get("protocol")
    .and_then(|value| DaemonProtocolInfo::deserialize(value).ok())
  else {
    bail!("invalid daemon hello");
  };
  if protocol.version < DAEMON_PROTOCOL_VERSION {
    bail!("The running Eukhe daemon does not support {command_type}.");
  }
  let socket_path = client.socket_path();
  client
        .request_with_timeout(command, timeout_ms)
        .await
        .map_err(|error| {
            if is_daemon_timeout(&error) {
                anyhow!(
                    "Timed out after {} waiting for the Eukhe daemon response to \"{command_type}\". {}\n\nCheck the daemon:\n    eukhe status",
                    crate::util_time::compact_duration(timeout_ms),
                    endpoint_details(socket_path)
                )
            } else if *client.reader_dead().borrow() {
                let mut reason = None;
                while let Ok(event) = events.try_recv() {
                    if let DaemonClientEvent::DaemonClosing { reason: closing } = event {
                        reason = Some(closing);
                    }
                }
                closed_error(reason.as_deref(), socket_path)
            } else {
                error
            }
        })
}

fn closed_error(reason: Option<&str>, socket_path: &Path) -> anyhow::Error {
  let reason = reason.map_or_default(|reason| format!(" Reason: {reason}."));
  anyhow!(
    "Connection to the Eukhe daemon closed.{reason} {}",
    endpoint_details(socket_path)
  )
}

fn daemon_log_path(socket_path: &Path) -> PathBuf {
  eukhe_daemon::paths::daemon_log_path(socket_path, &crate::config::get_agent_dir())
}

/// `Socket: <path>. Daemon log: <log path>.` (TS `daemonEndpointDetails`).
fn endpoint_details(socket_path: &Path) -> String {
  format!(
    "Socket: {}. Daemon log: {}.",
    socket_path.display(),
    daemon_log_path(socket_path).display()
  )
}

/// Node's `connect` error text for the same failure (`connect ENOENT
/// <path>` and friends).
fn node_connect_error(error: &std::io::Error, socket_path: &Path) -> String {
  const CODES: [(std::io::ErrorKind, &str); 3] = [
    (std::io::ErrorKind::NotFound, "ENOENT"),
    (std::io::ErrorKind::ConnectionRefused, "ECONNREFUSED"),
    (std::io::ErrorKind::PermissionDenied, "EACCES"),
  ];
  let path = socket_path.display();
  CODES
    .iter()
    .find_map(|&(kind, code)| (error.kind() == kind).then(|| format!("connect {code} {path}")))
    .unwrap_or_else(|| error.to_string())
}

/// Port of `parseDaemonClientCommand`: option scanning with `--` passthrough
/// semantics (`send`/`cron` keep the separator as an operand, the others
/// consume it). The command name is fixed by the public router.
fn parse_daemon_command(command: &str, args: &[String]) -> Result<ParsedDaemonCommand> {
  let mut parsed = ParsedDaemonCommand {
    socket_path: eukhe_client::paths::resolve_daemon_socket_path(None),
    json: false,
    positionals: Vec::new(),
    help: false,
  };
  let mut args = args.iter();
  while let Some(arg) = args.next() {
    match arg.as_str() {
      // send/cron parse `--` themselves as an end-of-flags separator.
      "--" => {
        if matches!(command, "cron" | "send") {
          parsed.positionals.push(arg.clone());
        }
        parsed.positionals.extend(args.cloned());
        break;
      }
      "--help" | "-h" => {
        parsed.help = true;
        break;
      }
      "--socket" | "--daemon-socket" => {
        let Some(value) = args.next() else {
          return Err(usage_error(format!("{arg} requires a value")));
        };
        parsed.socket_path = normalize_socket_path(value);
      }
      "--json" => parsed.json = true,
      _ => parsed.positionals.push(arg.clone()),
    }
  }
  Ok(parsed)
}

/// `normalizeSocketPath`: lexically resolve against the current directory.
fn normalize_socket_path(value: &str) -> PathBuf {
  let path = Path::new(value);
  if path.is_absolute() {
    path.to_path_buf()
  } else {
    std::env::current_dir()
      .unwrap_or_else(|_| PathBuf::from("."))
      .join(path)
  }
}

fn print_json(value: &Value) -> Result<()> {
  crate::json_out::print_json_document(value)
}

/// `requireActiveSessionId`: the first operand.
fn require_active_session_id(args: &[String]) -> Result<String> {
  let Some(id) = args.first().cloned() else {
    return Err(usage_error("Missing agent id or name"));
  };
  Ok(id)
}

/// `sessions` renders the same RPC as `list` as an operator table, or one
/// compact JSON row per session (identity, status, model, timestamps, branch).
fn run_list(client: &mut Daemon, command: &str, args: &[String], json: bool) -> Result<()> {
  if let Some(arg) = args
    .iter()
    .find(|arg| !matches!(arg.as_str(), "-a" | "--all"))
  {
    return Err(usage_error(format!("Unknown {command} option: {arg}")));
  }
  let all = !args.is_empty();
  let data = client.data(list_command(Some(all)))?;
  if json {
    if command == "list" {
      return print_json(&data);
    }
    for summary in session_rows(&data)? {
      crate::json_out::print_json_line(&crate::daemon_session_list::session_jsonl_row(summary))?;
    }
    return Ok(());
  }
  let Some(sessions) = get_session_summaries(&data) else {
    return print_json(&data);
  };
  if sessions.is_empty() {
    println!(
      "{}",
      if all {
        "No agents."
      } else {
        "No active agents."
      }
    );
  } else if command == "list" {
    println!("{}", format_session_list_table(sessions));
  } else {
    println!(
      "{}",
      crate::sessions_table_format::format_sessions_table(sessions, crate::util_time::now_ms())
    );
  }
  Ok(())
}

pub(crate) fn list_command(all: Option<bool>) -> DaemonCommand {
  DaemonCommand::List {
    id: None,
    all,
    cwd: None,
    session_dir: None,
    include_client_owned: None,
    rest: serde_json::Map::new(),
  }
}

pub(crate) fn list_sessions(data: &Value) -> Option<&[Value]> {
  data
    .get("sessions")
    .and_then(Value::as_array)
    .map(Vec::as_slice)
}

fn session_rows(data: &Value) -> Result<&[Value]> {
  let Some(sessions) = list_sessions(data) else {
    return Err(anyhow!("Daemon returned an invalid list response"));
  };
  Ok(sessions)
}

/// Whether `id` or the row's `sessionId` satisfies `test`.
fn row_id_matches(row: &Value, id: &str, test: impl Fn(&str) -> bool) -> bool {
  test(id) || string_field(row, "sessionId").is_some_and(test)
}

/// `resolveLiveSessionSelector`: match a name/id/session-id selector against
/// the live session list, with unambiguous hex-suffix fallback.
fn resolve_live_session_selector(client: &mut Daemon, selector: Option<&str>) -> Result<String> {
  let data = client.data(list_command(Some(false)))?;
  let mut sessions = session_rows(&data)?
    .iter()
    .filter_map(|row| string_field(row, "activeSessionId").map(|id| (id, row)));
  // With no selector every live agent is a candidate. Only pay for
  // normalized suffixes when an explicit selector had no exact match.
  let (first, second) = if let Some(selector) = selector {
    let mut exact = sessions.clone().filter(|(id, row)| {
      row_id_matches(row, id, |id| id == selector)
        || string_field(row, "sessionName") == Some(selector)
    });
    if let Some(first) = exact.next() {
      (Some(first), exact.next())
    } else {
      let mut suffix = sessions
        .filter(|(id, row)| row_id_matches(row, id, |id| matches_session_id_suffix(id, selector)));
      (suffix.next(), suffix.next())
    }
  } else {
    (sessions.next(), sessions.next())
  };
  match (first, second, selector) {
    (Some((id, _)), None, _) => Ok(id.to_owned()),
    (None, _, selector) => Err(anyhow!(selector.map_or_else(
      || "No active agents.".to_owned(),
      |selector| format!("Unknown active session: {selector}"),
    ))),
    (Some(_), Some(_), selector) => Err(anyhow!(selector.map_or_else(
      || "Several active agents; name one (see \"eukhe list\").".to_owned(),
      |selector| format!("Ambiguous active session \"{selector}\""),
    ))),
  }
}

fn run_kill(client: &mut Daemon, args: &[String], json: bool) -> Result<()> {
  let active_session_id = require_active_session_id(args)?;
  let response = client.request(DaemonCommand::Kill {
    id: None,
    active_session_id,
    rest: serde_json::Map::new(),
  })?;
  // A `--json` run echoes whatever the daemon sent (the raw payload, or
  // the whole frame when there is none); only a text run interprets it.
  if json {
    return response
      .data
      .as_ref()
      .map_or_else(|| print_json(&response_value(&response)), print_json);
  }
  let Some(data) = response.data.as_ref() else {
    println!("ok");
    return Ok(());
  };
  let Some(outcome) = data.get("stopOutcome") else {
    return print_json(data);
  };
  let outcome =
    StopOutcome::deserialize(outcome).context("malformed stopOutcome in the kill response")?;
  match outcome {
    StopOutcome::Settled => println!("ok"),
    StopOutcome::ForcedEffectsUnknown => {
      println!("ok (killed after the stop grace; the effects of its in-flight work are unknown)");
    }
    StopOutcome::Survived => {
      bail!("the session worker outlived the stop; the next daemon start finishes the stop")
    }
  }
  Ok(())
}

/// The response as the TS wire shape (`data ?? response` prints the frame the
/// daemon sent, including the `type` tag the typed struct does not carry).
fn response_value(response: &DaemonResponse) -> Value {
  let mut value = json!({
      "type": "response",
      "command": response.command,
      "success": response.success,
  });
  let object = value.as_object_mut().expect("response object");
  if let Some(id) = &response.id {
    object.insert("id".to_string(), json!(id));
  }
  if let Some(error) = &response.error {
    object.insert("error".to_string(), json!(error));
  }
  value
}

fn run_rename(client: &mut Daemon, args: &[String], json: bool) -> Result<()> {
  let active_session_id = require_active_session_id(args)?;
  let name = args[1..].join(" ").trim().to_string();
  if name.is_empty() {
    return Err(usage_error("Usage: eukhe rename <agent> <name>"));
  }
  let command = DaemonCommand::Rename {
    id: None,
    active_session_id,
    name: name.clone(),
    renamed_by: None,
    rest: serde_json::Map::new(),
  };
  client.render(command, json, |data| {
    let Some(active_id) = live_session_summary(&data) else {
      return print_json(&data);
    };
    let name = string_field(&data, "sessionName").unwrap_or(&name);
    println!("Renamed {active_id} to {}", crate::sanitize::line(name));
    Ok(())
  })
}

/// `state [<agent>] [--since <cursor>] [--follow]` and `state rewind-plan
/// <cursor> [<agent>]`: the session state tree of one live agent.
fn run_state(client: &mut Daemon, args: &[String], json: bool) -> Result<()> {
  let mut operands = args.iter().map(String::as_str).peekable();
  let rewind_target = operands
    .next_if_eq(&"rewind-plan")
    .map(|_| {
      let Some(cursor) = operands.next() else {
        return Err(usage_error(
          "Usage: eukhe state rewind-plan <cursor> [<agent>]",
        ));
      };
      cursor
        .parse()
        .map_err(|_| usage_error(format!("invalid cursor: {cursor}")))
    })
    .transpose()?;
  let mut since: Option<u64> = None;
  let mut follow = false;
  let mut selector: Option<&str> = None;
  while let Some(operand) = operands.next() {
    if operand == "--since" && rewind_target.is_none() {
      let Some(value) = operands.next() else {
        return Err(usage_error("--since requires a cursor"));
      };
      since = Some(
        value
          .parse()
          .map_err(|_| usage_error(format!("invalid cursor: {value} (--since takes a number)")))?,
      );
      continue;
    }
    if operand == "--follow" && rewind_target.is_none() {
      follow = true;
      continue;
    }
    if selector.is_some() || operand.starts_with("--") {
      return Err(usage_error(format!("Unknown state operand: {operand}")));
    }
    selector = Some(operand);
  }
  let active_session_id = resolve_live_session_selector(client, selector)?;
  if let Some(cursor) = rewind_target {
    let command = DaemonCommand::GetStateRewindPlan {
      id: None,
      active_session_id,
      cursor,
      rest: serde_json::Map::new(),
    };
    return client.render(command, json, |data| {
      let plan: StateRewindPlanReply =
        serde_json::from_value(data).context("malformed state rewind plan")?;
      let mut lines = vec![format!("rewind {} -> {}", plan.cursor, plan.target)];
      lines.extend(plan.effects.into_iter().map(|effect| {
        let (verb, node) = match effect {
          StateTreeEffect::Start(node) => ("start", node),
          StateTreeEffect::Stop(node) => ("stop", node),
          StateTreeEffect::Restore(node) => ("restore", node),
        };
        format!("{verb} {} {}", node.kind.name(), node.key)
      }));
      println!("{}", lines.join("\n"));
      Ok(())
    });
  }
  let command = if follow {
    DaemonCommand::SubscribeStateTree {
      id: None,
      active_session_id: active_session_id.clone(),
      since,
      rest: serde_json::Map::new(),
    }
  } else {
    DaemonCommand::GetStateTree {
      id: None,
      active_session_id: active_session_id.clone(),
      since,
      rest: serde_json::Map::new(),
    }
  };
  let data = client.data(command)?;
  if json {
    print_json(&data)?;
  }
  let reply: StateTreeReply = serde_json::from_value(data).context("malformed state tree")?;
  let (cursor, lines) = match &reply {
    StateTreeReply::Snapshot(snapshot) => (
      snapshot.cursor,
      (!json).then(|| state_snapshot_lines(snapshot)),
    ),
    StateTreeReply::Records(records) => (
      records.cursor,
      (!json).then(|| state_records_lines(records.from, records.cursor, &records.records)),
    ),
  };
  if let Some(lines) = lines {
    println!("{}", lines.join("\n"));
  }
  if follow {
    return follow_state_tree(client, &active_session_id, cursor, json);
  }
  Ok(())
}

/// Print each `state_tree_update` of the subscribed session, from the
/// cursor `have`: a frame the reply already covered is skipped, and an
/// overlapping one prints only its records after `have`. Runs until the
/// connection closes.
fn follow_state_tree(
  client: &mut Daemon,
  active_session_id: &str,
  mut have: u64,
  json: bool,
) -> Result<()> {
  loop {
    let Some(event) = client.runtime.block_on(client.events.recv()) else {
      return Err(closed_error(None, client.client.socket_path()));
    };
    match event {
      DaemonClientEvent::StateTreeUpdate {
        active_session_id: session,
        update,
      } => {
        if session != active_session_id || update.cursor <= have {
          continue;
        }
        if update.from > have {
          return Err(anyhow!(
                        "Missed the state tree records {have}..{}.\n\nRe-read them:\n    eukhe state --since {have} {active_session_id}",
                        update.from
                    ));
        }
        let skip = usize::try_from(have - update.from)?;
        let records = update.records.get(skip..).unwrap_or_default();
        if json {
          print_json(&json!({ "from": have, "cursor": update.cursor, "records": records }))?;
        } else {
          println!(
            "{}",
            state_records_lines(have, update.cursor, records).join("\n")
          );
        }
        have = update.cursor;
      }
      DaemonClientEvent::DaemonClosing { reason } => {
        return Err(closed_error(Some(&reason), client.client.socket_path()));
      }
      DaemonClientEvent::SessionClosed {
        active_session_id: session,
        reason,
      } => {
        if session == active_session_id {
          bail!("The agent session closed ({reason}).");
        }
      }
      DaemonClientEvent::SessionEvent { .. }
      | DaemonClientEvent::UndecodableSessionEvent { .. }
      | DaemonClientEvent::DirectLinkLost { .. }
      | DaemonClientEvent::SessionListItem { .. }
      | DaemonClientEvent::SessionListProgress { .. }
      | DaemonClientEvent::SideQuestionEvent { .. }
      | DaemonClientEvent::RosterUpdate { .. }
      | DaemonClientEvent::HeartbeatsChanged
      | DaemonClientEvent::SessionBinding { .. } => {}
    }
  }
}

/// Records as `eukhe state --since` prints them: `cursor <to> (from
/// <from>)`, then one line per change.
fn state_records_lines(from: u64, to: u64, records: &[StateTreeRecord]) -> Vec<String> {
  let mut lines = vec![format!("cursor {to} (from {from})")];
  for record in records {
    match record {
      StateTreeRecord::Do(op) => lines.push(state_op_line(op)),
      StateTreeRecord::Rewind(ops) => {
        lines.push("rewind".to_string());
        lines.extend(ops.iter().map(|op| format!("  {}", state_op_line(op))));
      }
    }
  }
  lines
}

/// The snapshot as `eukhe state` prints it: the cursor, then each node as
/// `<kind> <key>`, indented two spaces per level under its parent.
fn state_snapshot_lines(snapshot: &StateTreeSnapshot) -> Vec<String> {
  let mut lines = vec![format!("cursor {}", snapshot.cursor)];
  // Parents come before their children in id order. Depth belongs to the
  // traversal, not the sibling group: top-level nodes are depth zero.
  let mut children: HashMap<u64, Vec<&StateTreeNode>> = HashMap::new();
  for node in &snapshot.nodes {
    children.entry(node.parent).or_default().push(node);
  }
  let mut stack: Vec<(&StateTreeNode, usize)> = children
    .get(&0)
    .map_or_default(|top| top.iter().rev().map(|&node| (node, 0)).collect());
  while let Some((node, depth)) = stack.pop() {
    lines.push(format!(
      "{:width$}{} {}",
      "",
      node.kind.name(),
      node.key,
      width = depth * 2
    ));
    if let Some(below) = children.get(&node.id) {
      stack.extend(below.iter().rev().map(|&child| (child, depth + 1)));
    }
  }
  lines
}

/// One state tree change: `put <kind> <key> #<id> under #<parent>` or
/// `del #<id>`.
fn state_op_line(op: &StateTreeOp) -> String {
  match op {
    StateTreeOp::Put(node) => format!(
      "put {} {} #{} under #{}",
      node.kind.name(),
      node.key,
      node.id,
      node.parent
    ),
    StateTreeOp::Del { id } => format!("del #{id}"),
  }
}

/// What one `eukhe effects` run asks.
#[derive(Debug, PartialEq, Eq)]
struct EffectsRequest<'a> {
  selector: Option<&'a str>,
  /// With no correction, `effects [<agent>]` lists the ledger.
  correction: Option<EffectCorrection<'a>>,
}

/// `effects resolve <id> <ran|not-run> [<agent>]`: correct one.
#[derive(Debug, PartialEq, Eq)]
struct EffectCorrection<'a> {
  effect_id: &'a str,
  resolution: EffectResolution,
}

const EFFECTS_RESOLVE_USAGE: &str = "Usage: eukhe effects resolve <id> <ran|not-run> [<agent>]";

/// Parse the `effects` operands (the options are gone already).
fn parse_effects_args(args: &[String]) -> Result<EffectsRequest<'_>> {
  let unknown = |operand: &str| usage_error(format!("Unknown effects operand: {operand}"));
  let (correction, operands) = if args.first().is_some_and(|first| first == "resolve") {
    let [_, effect_id, word, rest @ ..] = args else {
      return Err(usage_error(EFFECTS_RESOLVE_USAGE));
    };
    let Some(resolution) = EffectResolution::from_word(word) else {
      return Err(usage_error(format!(
        "Unknown resolution: {word} (ran or not-run).\n\n{EFFECTS_RESOLVE_USAGE}"
      )));
    };
    (
      Some(EffectCorrection {
        effect_id,
        resolution,
      }),
      rest,
    )
  } else {
    // The list form diagnoses the second operand before checking the first.
    if let Some(extra) = args.get(1) {
      return Err(unknown(extra));
    }
    (None, args)
  };
  let Some((first, rest)) = operands.split_first() else {
    return Ok(EffectsRequest {
      selector: None,
      correction,
    });
  };
  if !rest.is_empty() || first.starts_with("--") {
    return Err(unknown(first));
  }
  Ok(EffectsRequest {
    selector: Some(first.as_str()),
    correction,
  })
}

/// `effects [<agent>]` and `effects resolve <id> <ran|not-run>
/// [<agent>]`: the ledger of one live agent (the irreversible effects
/// that ran, then the steps a restart treated as not run, when there are
/// any), and an optional correction of one of those steps.
fn run_effects(client: &mut Daemon, args: &[String], json: bool) -> Result<()> {
  let request = parse_effects_args(args)?;
  let active_session_id = resolve_live_session_selector(client, request.selector)?;
  let Some(EffectCorrection {
    effect_id,
    resolution,
  }) = request.correction
  else {
    return list_effects(client, active_session_id, json);
  };
  let command = DaemonCommand::ResolveUnknownEffect {
    id: None,
    active_session_id,
    effect_id: effect_id.to_owned(),
    resolution,
    rest: serde_json::Map::new(),
  };
  client.render(command, json, |data| {
    let reply: ResolvedEffectReply =
      serde_json::from_value(data).context("malformed resolved effect")?;
    println!("Corrected {}", crate::sanitize::line(&reply.effect.line()));
    Ok(())
  })
}

/// `effects [<agent>]`: the agent's whole ledger (spec I7). JSON is
/// `{"ran": [...], "unknown": [...]}`.
fn list_effects(client: &mut Daemon, active_session_id: String, json: bool) -> Result<()> {
  let ran = client.data(DaemonCommand::GetRanEffects {
    id: None,
    active_session_id: active_session_id.clone(),
    rest: serde_json::Map::new(),
  })?;
  let unknown = client.data(DaemonCommand::GetUnknownEffects {
    id: None,
    active_session_id,
    rest: serde_json::Map::new(),
  })?;
  let ran: RanEffectsReply = serde_json::from_value(ran).context("malformed ran effects")?;
  let unknown: UnknownEffectsReply =
    serde_json::from_value(unknown).context("malformed unknown effects")?;
  if json {
    return print_json(&json!({ "ran": ran.effects, "unknown": unknown.effects }));
  }
  println!(
    "{}",
    ledger_lines(&ran.effects, &unknown.effects).join("\n")
  );
  Ok(())
}

/// The ledger as `eukhe effects` prints it: the irreversible effects that
/// ran ([`ledger_text`]), then, when there are any, a blank line and the
/// steps a restart treated as not run ([`effects_lines`]).
fn ledger_lines(ran: &[RanEffect], unknown: &[UnknownEffect]) -> Vec<String> {
  let mut lines: Vec<String> = ledger_text(ran)
    .lines()
    .map(crate::sanitize::line)
    .collect();
  if !unknown.is_empty() {
    lines.push(String::new());
    lines.extend(effects_lines(unknown));
  }
  lines
}

/// The steps a restart treated as not run as `eukhe effects` prints them:
/// one line per step, oldest first (`<id> <kind>
/// <treated-not-run|ran|not-run> <what>`).
fn effects_lines(effects: &[UnknownEffect]) -> Vec<String> {
  if effects.is_empty() {
    return vec!["No step was treated as not run after a crash.".to_owned()];
  }
  effects
    .iter()
    .map(|effect| crate::sanitize::line(&effect.line()))
    .collect()
}

struct ParsedSendArgs {
  target_active_session_id: String,
  from_active_session_id: Option<String>,
  message: String,
  /// The advertised delivery lane: steering (default when the agent is
  /// busy) or a queued follow-up.
  delivery_mode: Option<&'static str>,
}

fn run_send(client: &mut Daemon, args: &[String], json: bool) -> Result<()> {
  let parsed = parse_send_args(args)?;
  let command = DaemonCommand::SendMessage {
    id: None,
    target_active_session_id: parsed.target_active_session_id,
    message: parsed.message,
    from_active_session_id: parsed.from_active_session_id,
    agent_origin: None,
    delivery_mode: parsed.delivery_mode.map(serde_json::Value::from),
    audience: None,
    worker_token: None,
    rest: serde_json::Map::new(),
  };
  client.render(command, json, |data| {
    // `isAgentMessageReceipt`: a target block with a routable active id.
    let Some(id) = string_field(&data, "target.activeSessionId") else {
      println!("ok");
      return Ok(());
    };
    let target = string_field(&data, "target.sessionName").unwrap_or(id);
    if string_field(&data, "deliveryStatus") == Some("queued") {
      println!("Queued for {target}");
    } else {
      println!("Sent to {target}");
    }
    Ok(())
  })
}

fn parse_send_args(args: &[String]) -> Result<ParsedSendArgs> {
  const USAGE: &str = "Usage: eukhe send [--from <agent>] <agent> [--message <message>|<message>]";
  let mut from_active_session_id = None;
  let mut words = Vec::new();
  let mut delivery_mode = None;
  let mut args = args.iter().map(String::as_str);
  while let Some(arg) = args.next() {
    match arg {
      "--" => {
        words.extend(args);
        break;
      }
      "--steer" | "--follow-up" => {
        if delivery_mode.is_some() {
          return Err(usage_error("--steer and --follow-up cannot be combined."));
        }
        delivery_mode = Some(if arg == "--steer" {
          "steer"
        } else {
          "follow_up"
        });
      }
      "--from" => {
        let Some(value) = args.next() else {
          return Err(usage_error("--from requires a session id or name"));
        };
        from_active_session_id = Some(value);
      }
      "--message" => {
        if words.is_empty() {
          return Err(usage_error(
            "--message must appear after the target session",
          ));
        }
        let Some(message) = args.next() else {
          return Err(usage_error("--message requires message text"));
        };
        if words.len() != 1 || args.next().is_some() {
          return Err(usage_error(USAGE));
        }
        words.push(message);
        break;
      }
      option if option.starts_with("--") => {
        return Err(usage_error(format!(
          "Unknown option for send: {arg} (use -- before message text starting with --)"
        )));
      }
      word => words.push(word),
    }
  }
  let Some((target, parts)) = words.split_first() else {
    return Err(usage_error(USAGE));
  };
  let message = parts.join(" ");
  let message = message.trim();
  if message.is_empty() {
    return Err(usage_error(USAGE));
  }
  Ok(ParsedSendArgs {
    target_active_session_id: (*target).to_owned(),
    from_active_session_id: from_active_session_id.map(str::to_owned),
    message: message.to_owned(),
    delivery_mode,
  })
}

fn run_cron(client: &mut Daemon, args: &[String], json: bool) -> Result<()> {
  const CRON_COMMANDS: [NamedDaemonHandler; 6] = [
    ("list", run_cron_list),
    ("add", run_cron_add),
    ("schedule", run_cron_add),
    ("cancel", run_cron_cancel),
    ("delete", run_cron_cancel),
    ("remove", run_cron_cancel),
  ];
  let subcommand = args.first().map_or("list", String::as_str);
  let Some(&(_, run)) = CRON_COMMANDS.iter().find(|(name, _)| *name == subcommand) else {
    return Err(usage_error(format!(
      "Unknown schedule command: {subcommand}"
    )));
  };
  run(client, args, json)
}

fn run_cron_list(client: &mut Daemon, args: &[String], json: bool) -> Result<()> {
  let operands = args.iter().skip(1);
  let include_inactive = operands
    .clone()
    .any(|arg| matches!(arg.as_str(), "--all" | "-a"));
  let selector = operands
    .map(String::as_str)
    .filter(|arg| !arg.starts_with('-'))
    .find(|arg| *arg != "list");
  let active_session_id = selector
    .map(|agent| resolve_live_session_selector(client, Some(agent)))
    .transpose()?;
  let command = DaemonCommand::CronList {
    id: None,
    active_session_id,
    include_inactive: Some(include_inactive),
    rest: serde_json::Map::new(),
  };
  client.render(command, json, |data| {
    let Some(jobs) = data.get("jobs").and_then(Value::as_array) else {
      return print_json(&data);
    };
    if jobs.is_empty() {
      println!("No scheduled prompts.");
    }
    for job in jobs {
      println!("{}", format_agent_cron_job(job));
    }
    Ok(())
  })
}

fn run_cron_add(client: &mut Daemon, args: &[String], json: bool) -> Result<()> {
  let usage = "Usage: eukhe schedule add <agent> <schedule> -- <message>";
  let Some(separator) = args
    .iter()
    .position(|arg| arg == "--")
    .filter(|&separator| separator > 2)
  else {
    return Err(usage_error(usage));
  };
  let schedule = args[2..separator].join(" ").trim().to_string();
  let message = args[separator + 1..].join(" ").trim().to_string();
  if schedule.is_empty() || message.is_empty() {
    return Err(usage_error(usage));
  }
  let command = DaemonCommand::CronAdd {
    id: None,
    active_session_id: args[1].clone(),
    schedule,
    prompt: message,
    promote_owned_session: None,
    rest: serde_json::Map::new(),
  };
  client.render_job(command, json, "Scheduled prompt.", |id, data| {
    let next_run = string_field(data, "job.nextRunAt").unwrap_or("-");
    println!("Scheduled {id} next={next_run}");
  })
}

fn run_cron_cancel(client: &mut Daemon, args: &[String], json: bool) -> Result<()> {
  let Some(job_id) = args.get(1) else {
    return Err(usage_error("Usage: eukhe schedule cancel <job>"));
  };
  let command = DaemonCommand::CronCancel {
    id: None,
    active_session_id: None,
    job_id: job_id.clone(),
    rest: serde_json::Map::new(),
  };
  client.render_job(command, json, "Cancelled cron job.", |id, _| {
    println!("Cancelled {id}");
  })
}

/// `formatAgentCronJob`: the one-line schedule list entry. The label,
/// prompt, expression, and last error are model- or user-authored text, so
/// they render through the remote-text sanitizer.
fn format_agent_cron_job(job: &Value) -> String {
  let id = string_field(job, "id").unwrap_or_default();
  let status = string_field(job, "status").unwrap_or_default();
  let label = string_field(job, "label")
    .map_or_default(|label| format!(" label=\"{}\"", crate::sanitize::line(label)));
  let next = cron_datetime(job.get("nextRunAt"));
  let last = cron_datetime(job.get("lastRunAt"));
  let skipped = job
    .get("lastSkippedAt")
    .map_or_default(|value| format!(" skipped={}", cron_datetime(Some(value))));
  let run_count = job
    .get("runCount")
    .and_then(Value::as_f64)
    .unwrap_or_default();
  let expression =
    crate::sanitize::line(string_field(job, "schedule.expression").unwrap_or_default());
  let prompt = crate::sanitize::line(string_field(job, "prompt").unwrap_or_default())
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ");
  let preview: String = prompt.chars().take(80).collect();
  let error = string_field(job, "lastError")
    .map_or_default(|error| format!(" error={}", crate::sanitize::line(error)));
  format!(
        "{id} {status}{label} next={next} last={last}{skipped} runs={run_count} schedule=\"{expression}\" prompt=\"{preview}\"{error}"
    )
}

/// `toLocaleString()` for a cron timestamp: en-US long-form-ish date with a
/// 12-hour clock, e.g. `9/16/2026, 6:36:59 PM`. Rendered in UTC; a daemon
/// machine running a non-UTC system timezone shifts the wall-clock part.
fn cron_datetime(value: Option<&Value>) -> String {
  let Some(ms) = value
    .and_then(Value::as_str)
    .and_then(crate::daemon_session_list::parse_iso_ms)
  else {
    return "-".to_string();
  };
  let seconds = ms / 1000;
  let seconds_of_day = seconds % 86_400;
  let hour24 = seconds_of_day / 3600;
  let minute = (seconds_of_day % 3600) / 60;
  let second = seconds_of_day % 60;
  let hour12 = (hour24 + 11) % 12 + 1;
  let meridiem = if hour24 < 12 { "AM" } else { "PM" };
  let days = seconds / 86_400;
  let (year, month, day) = eukhe_types::calendar::civil_from_days(days as i64);
  format!("{month}/{day}/{year}, {hour12}:{minute:02}:{second:02} {meridiem}")
}

#[cfg(test)]
#[path = "daemon_command_tests.rs"]
mod tests;
