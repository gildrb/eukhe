//! The daemon-backed command runner behind the public commands `list`,
//! `sessions`, `stop`, `rename`, `state`, `effects`, `send`, and
//! `schedule`: argument parsing, request shaping, and output rendering.
//! Ported from
//! `cli/daemon-command.ts` (the `handleDaemonCommand` surface reachable
//! from public routing).
//!
//! `schedule` maps to the internal `cron` command and `stop` to `kill`, exactly
//! like `runInternalAgentCommand`/`runNestedAgentCommand` in public-command.ts.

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
use crate::public_command::{exit_code_for, usage_error, UsageError};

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

/// The machine error class for one daemon-command failure: a stable
/// reason for the JSON error document.
fn json_error_reason(error: &anyhow::Error, message: &str) -> &'static str {
    if error.downcast_ref::<UsageError>().is_some() {
        if message.starts_with("Unknown") {
            "unknown_command"
        } else {
            "invalid_arguments"
        }
    } else if message.starts_with("Timed out") {
        "timeout"
    } else if message.starts_with("Failed to connect")
        || message.starts_with("Connection to the Eukhe daemon closed")
    {
        "network_error"
    } else {
        "api_error"
    }
}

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
    let result = Daemon::connect(&parsed.socket_path).and_then(|mut client| match command {
        "list" | "sessions" => run_list(&mut client, command, args, json),
        "kill" => run_kill(&mut client, args, json),
        "rename" => run_rename(&mut client, args, json),
        "state" => run_state(&mut client, args, json),
        "effects" => run_effects(&mut client, args, json),
        "send" => run_send(&mut client, args, json),
        "cron" => run_cron(&mut client, args, json),
        other => bail!("Unknown daemon command: {other}"),
    });
    match result {
        Ok(()) => Ok(None),
        Err(error) if json => {
            let message = error.to_string();
            crate::json_out::print_json_error(
                "error",
                json_error_reason(&error, &message),
                &message,
            );
            Ok(Some(exit_code_for(&error)))
        }
        Err(error) => Err(error),
    }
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
        let data = self.data(command)?;
        if json {
            return print_json(&data);
        }
        text(data)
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
            if let Some(id) = string_field(&data, "job.id") {
                text(id, &data);
            } else {
                println!("{fallback}");
            }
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
    let protocol = client
        .hello()
        .get("protocol")
        .and_then(|value| DaemonProtocolInfo::deserialize(value).ok())
        .ok_or_else(|| anyhow!("invalid daemon hello"))?;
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
    let path = socket_path.display();
    match error.kind() {
        std::io::ErrorKind::NotFound => format!("connect ENOENT {path}"),
        std::io::ErrorKind::ConnectionRefused => format!("connect ECONNREFUSED {path}"),
        std::io::ErrorKind::PermissionDenied => format!("connect EACCES {path}"),
        _ => error.to_string(),
    }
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
                let value = args
                    .next()
                    .ok_or_else(|| usage_error(format!("{arg} requires a value")))?;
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
    args.first()
        .cloned()
        .ok_or_else(|| usage_error("Missing agent id or name"))
}

// ---------------------------------------------------------------------------
// list
// ---------------------------------------------------------------------------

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
            crate::json_out::print_json_line(&crate::daemon_session_list::session_jsonl_row(
                summary,
            ))?;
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
            crate::sessions_table_format::format_sessions_table(
                sessions,
                crate::daemon_session_list::now_ms()
            )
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
    data.get("sessions")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
}

fn session_rows(data: &Value) -> Result<&[Value]> {
    list_sessions(data).ok_or_else(|| anyhow!("Daemon returned an invalid list response"))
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
            *id == selector
                || string_field(row, "sessionId") == Some(selector)
                || string_field(row, "sessionName") == Some(selector)
        });
        if let Some(first) = exact.next() {
            (Some(first), exact.next())
        } else {
            let mut suffix = sessions.filter(|(id, row)| {
                matches_session_id_suffix(id, selector)
                    || string_field(row, "sessionId")
                        .is_some_and(|id| matches_session_id_suffix(id, selector))
            });
            (suffix.next(), suffix.next())
        }
    } else {
        (sessions.next(), sessions.next())
    };
    match (first, second, selector) {
        (Some((id, _)), None, _) => Ok(id.to_owned()),
        (None, _, None) => Err(anyhow!("No active agents.")),
        (None, _, Some(selector)) => Err(anyhow!("Unknown active session: {selector}")),
        (Some(_), Some(_), None) => Err(anyhow!(
            "Several active agents; name one (see \"eukhe list\")."
        )),
        (Some(_), Some(_), Some(selector)) => {
            Err(anyhow!("Ambiguous active session \"{selector}\""))
        }
    }
}

// ---------------------------------------------------------------------------
// kill (stop)
// ---------------------------------------------------------------------------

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
        return match response.data.as_ref() {
            Some(data) => print_json(data),
            None => print_json(&response_value(&response)),
        };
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
        StopOutcome::ForcedEffectsUnknown => println!(
            "ok (killed after the stop grace; the effects of its in-flight work are unknown)"
        ),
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

// ---------------------------------------------------------------------------
// rename
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// state
// ---------------------------------------------------------------------------

/// `state [<agent>] [--since <cursor>] [--follow]` and `state rewind-plan
/// <cursor> [<agent>]`: the session state tree of one live agent.
fn run_state(client: &mut Daemon, args: &[String], json: bool) -> Result<()> {
    let mut operands = args.iter().map(String::as_str).peekable();
    let rewind_target = if operands.next_if_eq(&"rewind-plan").is_some() {
        let cursor = operands
            .next()
            .ok_or_else(|| usage_error("Usage: eukhe state rewind-plan <cursor> [<agent>]"))?;
        Some(
            cursor
                .parse()
                .map_err(|_| usage_error(format!("invalid cursor: {cursor}")))?,
        )
    } else {
        None
    };
    let mut since: Option<u64> = None;
    let mut follow = false;
    let mut selector: Option<&str> = None;
    while let Some(operand) = operands.next() {
        if operand == "--since" && rewind_target.is_none() {
            let value = operands
                .next()
                .ok_or_else(|| usage_error("--since requires a cursor"))?;
            since = Some(value.parse().map_err(|_| {
                usage_error(format!("invalid cursor: {value} (--since takes a number)"))
            })?);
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
            for effect in plan.effects {
                let (verb, node) = match effect {
                    StateTreeEffect::Start(node) => ("start", node),
                    StateTreeEffect::Stop(node) => ("stop", node),
                    StateTreeEffect::Restore(node) => ("restore", node),
                };
                lines.push(format!("{verb} {} {}", node.kind.name(), node.key));
            }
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
                    print_json(
                        &json!({ "from": have, "cursor": update.cursor, "records": records }),
                    )?;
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
    // Parents come before their children in id order, so one pass knows
    // the depth of every parent. A top node hangs under the root (`0`).
    let mut depths: HashMap<u64, usize> = HashMap::new();
    let mut children: HashMap<u64, Vec<&StateTreeNode>> = HashMap::new();
    for node in &snapshot.nodes {
        let depth = depths.get(&node.parent).map_or(0, |depth| depth + 1);
        depths.insert(node.id, depth);
        children.entry(node.parent).or_default().push(node);
    }
    let mut stack: Vec<&StateTreeNode> = children
        .get(&0)
        .map_or_default(|top| top.iter().rev().copied().collect());
    while let Some(node) = stack.pop() {
        let depth = depths.get(&node.id).copied().unwrap_or_default();
        lines.push(format!(
            "{}{} {}",
            "  ".repeat(depth),
            node.kind.name(),
            node.key
        ));
        if let Some(below) = children.get(&node.id) {
            stack.extend(below.iter().rev().copied());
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

// ---------------------------------------------------------------------------
// effects
// ---------------------------------------------------------------------------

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
        let resolution = EffectResolution::from_word(word).ok_or_else(|| {
            usage_error(format!(
                "Unknown resolution: {word} (ran or not-run).\n\n{EFFECTS_RESOLVE_USAGE}"
            ))
        })?;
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
    let selector = match operands {
        [] => None,
        [agent] if !agent.starts_with("--") => Some(agent.as_str()),
        [extra, ..] => return Err(unknown(extra)),
    };
    Ok(EffectsRequest {
        selector,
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

// ---------------------------------------------------------------------------
// send
// ---------------------------------------------------------------------------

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
    const USAGE: &str =
        "Usage: eukhe send [--from <agent>] <agent> [--message <message>|<message>]";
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
                from_active_session_id = Some(
                    args.next()
                        .ok_or_else(|| usage_error("--from requires a session id or name"))?,
                );
            }
            "--message" => {
                if words.is_empty() {
                    return Err(usage_error(
                        "--message must appear after the target session",
                    ));
                }
                let message = args
                    .next()
                    .ok_or_else(|| usage_error("--message requires message text"))?;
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
    let (target, parts) = words.split_first().ok_or_else(|| usage_error(USAGE))?;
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

// ---------------------------------------------------------------------------
// cron (schedule)
// ---------------------------------------------------------------------------

fn run_cron(client: &mut Daemon, args: &[String], json: bool) -> Result<()> {
    let subcommand = args.first().map_or("list", String::as_str);
    match subcommand {
        "list" => run_cron_list(client, args, json),
        "add" | "schedule" => run_cron_add(client, args, json),
        "cancel" | "delete" | "remove" => run_cron_cancel(client, args, json),
        other => Err(usage_error(format!("Unknown schedule command: {other}"))),
    }
}

fn run_cron_list(client: &mut Daemon, args: &[String], json: bool) -> Result<()> {
    let operands = args.iter().skip(1);
    let include_inactive = operands.clone().any(|arg| arg == "--all" || arg == "-a");
    let selector = operands
        .map(String::as_str)
        .find(|arg| !arg.starts_with('-') && *arg != "list");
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
    let separator = args
        .iter()
        .position(|arg| arg == "--")
        .filter(|&separator| separator > 2)
        .ok_or_else(|| usage_error(usage))?;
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
    let seconds_of_day = (ms / 1000) % 86_400;
    let hour24 = seconds_of_day / 3600;
    let minute = (seconds_of_day % 3600) / 60;
    let second = seconds_of_day % 60;
    let hour12 = (hour24 + 11) % 12 + 1;
    let meridiem = if hour24 < 12 { "AM" } else { "PM" };
    let days = (ms / 1000) / 86_400;
    let (year, month, day) = civil_from_days(days);
    format!("{month}/{day}/{year}, {hour12}:{minute:02}:{second:02} {meridiem}")
}

/// Civil date from days since the epoch (Howard Hinnant's algorithm).
fn civil_from_days(days: u64) -> (i64, u32, u32) {
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { y + 1 } else { y }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(std::string::ToString::to_string).collect()
    }

    #[test]
    fn parse_consumes_socket_json_and_separator() {
        let parsed =
            parse_daemon_command("list", &args(&["--json", "--socket", "/s", "-a"])).unwrap();
        assert_eq!(parsed.socket_path, PathBuf::from("/s"));
        assert!(parsed.json);
        assert_eq!(parsed.positionals, args(&["-a"]));

        let missing = parse_daemon_command("list", &args(&["--daemon-socket"])).unwrap_err();
        assert_eq!(missing.to_string(), "--daemon-socket requires a value");
    }

    #[test]
    fn separator_passes_through_only_for_send_and_cron() {
        let send = parse_daemon_command("send", &args(&["target", "--", "hi", "there"])).unwrap();
        assert_eq!(send.positionals, args(&["target", "--", "hi", "there"]));
        let list = parse_daemon_command("list", &args(&["--", "-a"])).unwrap();
        assert_eq!(list.positionals, args(&["-a"]));
    }

    #[test]
    fn state_snapshot_lines_indent_each_node_under_its_parent() {
        use eukhe_types::daemon::StateTreeKind;
        let node = |id, parent, kind, key: &str| StateTreeNode {
            id,
            parent,
            kind,
            key: key.to_string(),
            value: Value::Null,
        };
        let snapshot = StateTreeSnapshot {
            cursor: 7,
            seq: Some(4),
            nodes: vec![
                node(1, 0, StateTreeKind::Conversation, "1"),
                node(2, 0, StateTreeKind::Document, "9"),
                node(3, 1, StateTreeKind::Task, "12"),
                node(4, 3, StateTreeKind::Document, "13"),
                node(5, 1, StateTreeKind::Entry, "14"),
            ],
        };
        assert_eq!(
            state_snapshot_lines(&snapshot),
            [
                "cursor 7",
                "conversation 1",
                "  task 12",
                "    document 13",
                "  entry 14",
                "document 9",
            ]
        );
    }

    /// `effects` lists (one optional agent); `effects resolve` takes an
    /// id, `ran` or `not-run`, and an optional agent; anything else is a
    /// usage error.
    #[test]
    fn effects_args_parse() {
        let list = args(&[]);
        assert_eq!(
            parse_effects_args(&list).unwrap(),
            EffectsRequest {
                selector: None,
                correction: None
            }
        );
        let agent = args(&["worker"]);
        assert_eq!(
            parse_effects_args(&agent).unwrap(),
            EffectsRequest {
                selector: Some("worker"),
                correction: None,
            }
        );
        let resolve = args(&["resolve", "tool:c1", "not-run", "worker"]);
        assert_eq!(
            parse_effects_args(&resolve).unwrap(),
            EffectsRequest {
                correction: Some(EffectCorrection {
                    effect_id: "tool:c1",
                    resolution: EffectResolution::NotRun,
                }),
                selector: Some("worker"),
            }
        );
        let ran = args(&["resolve", "job:7", "ran"]);
        assert_eq!(
            parse_effects_args(&ran).unwrap(),
            EffectsRequest {
                correction: Some(EffectCorrection {
                    effect_id: "job:7",
                    resolution: EffectResolution::Ran,
                }),
                selector: None,
            }
        );
        for (operands, error) in [
            (vec!["resolve", "tool:c1"], EFFECTS_RESOLVE_USAGE.to_owned()),
            (
                vec!["resolve", "tool:c1", "maybe"],
                format!("Unknown resolution: maybe (ran or not-run).\n\n{EFFECTS_RESOLVE_USAGE}"),
            ),
            (
                vec!["resolve", "tool:c1", "ran", "a", "b"],
                "Unknown effects operand: a".to_owned(),
            ),
            (vec!["a", "b"], "Unknown effects operand: b".to_owned()),
            (vec!["--all"], "Unknown effects operand: --all".to_owned()),
        ] {
            let operands = args(&operands);
            assert_eq!(
                parse_effects_args(&operands).unwrap_err().to_string(),
                error
            );
        }
    }

    #[test]
    fn effects_lines_show_each_effect_or_none() {
        assert_eq!(
            effects_lines(&[]),
            ["No step was treated as not run after a crash."]
        );
        let effect = UnknownEffect {
            id: "tool:c1".to_owned(),
            kind: eukhe_types::effects::EffectKind::Tool,
            what: "bash: make deploy".to_owned(),
            at: 0.0,
            cause: Some(eukhe_types::effects::UnknownCause::NotRepeatSafe),
            settled_run: Some(1),
            resolution: None,
        };
        assert_eq!(
            effects_lines(&[effect]),
            ["tool:c1 tool treated-not-run bash: make deploy"]
        );
    }

    /// `eukhe effects` prints the irreversible effects that ran, then the
    /// steps treated as not run only when there are any.
    #[test]
    fn ledger_lines_show_the_ran_effects_then_the_unknown_steps() {
        let push = RanEffect {
            id: "e1".to_owned(),
            key: "s1:c1:0".to_owned(),
            run: 1,
            kind: eukhe_types::effects::RanKind::ShellStep,
            command: "git push origin main".to_owned(),
            classes: vec![eukhe_types::effects::EffectClass::Net],
            agent: Some("fix-tests".to_owned()),
            session_id: "s2".into(),
            at_ms: 0,
        };
        let cut = UnknownEffect {
            id: "tool:c1".to_owned(),
            kind: eukhe_types::effects::EffectKind::Tool,
            what: "bash: make deploy".to_owned(),
            at: 0.0,
            cause: Some(eukhe_types::effects::UnknownCause::NotRepeatSafe),
            settled_run: Some(1),
            resolution: None,
        };
        assert_eq!(
            (
                ledger_lines(&[], &[]),
                ledger_lines(std::slice::from_ref(&push), &[cut])
            ),
            (
                vec!["No irreversible effect ran in this session.".to_owned()],
                vec![
                    "Irreversible effects ran in this session:".to_owned(),
                    "- e1 git push origin main (net; subagent fix-tests)".to_owned(),
                    String::new(),
                    "tool:c1 tool treated-not-run bash: make deploy".to_owned(),
                ]
            )
        );
    }

    #[test]
    fn send_args_match_ts_usage_rules() {
        let parsed = parse_send_args(&args(&["--from", "me", "target", "hello", "there"])).unwrap();
        assert_eq!(parsed.target_active_session_id, "target");
        assert_eq!(parsed.from_active_session_id.as_deref(), Some("me"));
        assert_eq!(parsed.message, "hello there");

        let flag = parse_send_args(&args(&["target", "--message", "queued"])).unwrap();
        assert_eq!(flag.message, "queued");

        let explicit_and_positional =
            parse_send_args(&args(&["target", "--message", "queued", "extra"]));
        assert!(explicit_and_positional.is_err());

        let unknown = parse_send_args(&args(&["target", "--bogus"]));
        assert!(unknown.is_err());

        let no_target = parse_send_args(&args(&["--message", "text"]));
        assert!(no_target.is_err());
    }

    #[test]
    fn cron_job_line_matches_captured_ts_golden() {
        let job = json!({
            "id": "0451e5a9-951c-457b-ae76-ea3142ea5d25",
            "status": "active",
            "nextRunAt": "2026-09-16T18:36:59.287Z",
            "runCount": 0,
            "schedule": { "expression": "every 5 minutes" },
            "prompt": "do   the thing",
        });
        assert_eq!(
            format_agent_cron_job(&job),
            "0451e5a9-951c-457b-ae76-ea3142ea5d25 active next=9/16/2026, 6:36:59 PM last=- runs=0 schedule=\"every 5 minutes\" prompt=\"do the thing\""
        );
    }

    #[test]
    fn connect_error_matches_node_text() {
        let dir = tempfile::TempDir::new().unwrap();
        let socket = dir.path().join("missing.sock");
        let error = Daemon::connect(&socket).err().unwrap();
        assert_eq!(
            error.to_string(),
            format!(
                "Failed to connect to the Eukhe daemon: connect ENOENT {}. {}\n\nStart a session so a daemon is running, or point --daemon-socket at the running one:\n    eukhe",
                socket.display(),
                endpoint_details(&socket)
            )
        );
    }

    #[test]
    fn socket_close_reports_daemon_closing_reason() {
        use std::io::{BufRead, Write};
        let dir = tempfile::TempDir::new().unwrap();
        let socket = dir.path().join("daemon.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .write_all(b"{\"type\":\"daemon_hello\",\"protocol\":{\"name\":\"eukhe.daemon\",\"version\":7}}\n{\"type\":\"daemon_closing\",\"reason\":\"shutdown\"}\n")
                .unwrap();
            // Drain the request so the close is a clean EOF, not a reset.
            let mut request = String::new();
            std::io::BufReader::new(stream)
                .read_line(&mut request)
                .unwrap();
        });
        let mut daemon = Daemon::connect(&socket).unwrap();
        let error = daemon.request(list_command(Some(false))).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "Connection to the Eukhe daemon closed. Reason: shutdown. {}",
                endpoint_details(&socket)
            )
        );
        server.join().unwrap();
    }
}
