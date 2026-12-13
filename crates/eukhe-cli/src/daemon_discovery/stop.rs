//! Stopping the discovered daemons (TS `cli/daemon-ps.ts` reap/shutdown
//! half): the pure action planners, the safe re-probing executors, and the
//! three command drivers (`status`/`doctor`/`shutdown` output).
//!
//! Divergences from TS, deliberate:
//! - TS's `stopHiddenSupervisors` loop kills duplicate daemons it finds
//!   listening on one socket path (a handoff-era artifact); the Rust
//!   supervisor's socket lease makes two owners of one path impossible, so
//!   the loop is not ported.
//! - TS's `acquireDaemonShutdownAdmission` (supervisor-ownership
//!   coordination during update handoffs) has no Rust counterpart yet.
//! - The supervisor-ownership registry rule of the TS state-root matcher is
//!   not ported; a named socket (`--daemon-socket` or `EUKHE_DAEMON_SOCKET`)
//!   or agent dir scopes the invocation instead (see the module docs).

use std::path::Path;

use crate::styling::Sgr;
use eukhe_types::daemon::DaemonCommand;
use serde::Serialize;

use super::format::print_report;
use super::kill::{
    force_kill_daemon, force_stop_tracked_workers, kill_daemon, remove_socket_file,
    terminate_verified_residuals,
};
use super::plan::{
    plan_reap, plan_shutdown_all, plan_shutdown_confirmation, ReapActionKind,
    ShutdownConfirmationPlan,
};
use super::{
    discover_daemons, is_daemon_process_listening, probe_daemon, DaemonInfo, DaemonStateRoot,
};

/// `status` (TS `runPs`): the daemons discovered in the given state root as
/// JSON or as the table. The JSON is the top-level array of services (the
/// rows themselves, with no wrapping object).
pub(crate) fn run_ps(json: bool, root: &DaemonStateRoot) -> i32 {
    let daemons = discover_daemons(root);
    if json {
        return crate::json_out::print_result(&daemons);
    }
    if daemons.is_empty() {
        println!("No background services.");
        return 0;
    }
    println!(
        "{}",
        super::format_daemon_list_table(&daemons, crate::styling::Styling::for_stdout())
    );
    0
}

/// `doctor --fix` (TS `runReap`): clean up clearly-safe daemons. Returns the
/// process exit code (always 0 -- failures are reported as kept lines).
pub(crate) fn run_reap(json: bool, root: &DaemonStateRoot) -> i32 {
    let daemons = discover_daemons(root);
    let mut report = StopReport::default();
    for action in plan_reap(&daemons, false) {
        let socket = &action.daemon.socket_path;
        let pid = action.daemon.pid;
        let outcome = match action.kind {
            ReapActionKind::Skip => StopOutcome::Skipped(action.reason.unwrap_or_default()),
            // Re-probe before unlinking: a listener may have appeared.
            ReapActionKind::RemoveFile if probe_daemon(socket).reachable => {
                StopOutcome::Skipped("now reachable; not removing socket file".to_string())
            }
            ReapActionKind::RemoveFile => remove_stale_socket(socket),
            // Never signal a daemon that started answering since discovery.
            ReapActionKind::Kill if !probe_daemon(socket).reachable => {
                let pid = pid.unwrap_or(0);
                kill_daemon(pid);
                remove_socket_file(socket);
                StopOutcome::Reaped(format!("killed unreachable daemon (pid {pid})"))
            }
            ReapActionKind::Kill | ReapActionKind::Shutdown => reap_reachable_daemon(socket, pid),
        };
        report.record(socket, outcome);
    }
    if json {
        return crate::json_out::print_result(&ReapReport {
            reaped: action_entries(&report.actions),
            skipped: reason_entries(&report.reasons),
        });
    }
    print_report(
        &report.actions,
        &report.reasons,
        "reaped",
        "kept  ",
        Sgr::Dim,
    );
    0
}

/// Ask a reachable daemon to stop, but only after a fresh probe confirms it
/// is idle (TS `reapReachableDaemon`).
fn reap_reachable_daemon(socket_path: &Path, pid: Option<u32>) -> StopOutcome {
    let probe = probe_daemon(socket_path);
    if !probe.reachable {
        return StopOutcome::Skipped("no longer reachable".to_string());
    }
    let count = match probe.session_count {
        Some(0) => return stop_idle_daemon(socket_path, pid),
        Some(1) => "1 session".to_string(),
        Some(count) => format!("{count} sessions"),
        None => "an unknown number of sessions".to_string(),
    };
    StopOutcome::Skipped(format!("now has {count}"))
}

fn stop_idle_daemon(socket_path: &Path, pid: Option<u32>) -> StopOutcome {
    if shutdown_daemon(socket_path, false) {
        StopOutcome::Reaped(format!(
            "stopped idle background service{}",
            pid.map_or_default(|pid| format!(" (pid {pid})"))
        ))
    } else {
        StopOutcome::Skipped("shutdown request failed".to_string())
    }
}

enum StopOutcome {
    Reaped(String),
    Skipped(String),
}

#[derive(Default)]
struct StopReport {
    actions: Vec<(String, String)>,
    reasons: Vec<(String, String)>,
}

impl StopReport {
    fn record(&mut self, socket: &Path, outcome: StopOutcome) {
        let path = socket.display().to_string();
        match outcome {
            StopOutcome::Reaped(action) => self.actions.push((path, action)),
            StopOutcome::Skipped(reason) => self.reasons.push((path, reason)),
        }
    }

    fn shutdown_report(&self) -> ShutdownReport<'_> {
        ShutdownReport {
            stopped: action_entries(&self.actions),
            failed: reason_entries(&self.reasons),
        }
    }
}

fn remove_stale_socket(socket: &Path) -> StopOutcome {
    if remove_socket_file(socket) {
        StopOutcome::Reaped("removed stale socket file".to_string())
    } else {
        StopOutcome::Skipped("could not remove socket file".to_string())
    }
}

/// `shutdown` (TS `runShutdownAll` + `runShutdownAllConverging`). Returns the
/// process exit code: 1 when anything failed (or the JSON confirmation
/// error), 0 otherwise.
pub(crate) fn run_shutdown_all(json: bool, force: bool, root: &DaemonStateRoot) -> i32 {
    let daemons = discover_daemons(root);
    match plan_shutdown_confirmation(
        daemons.len(),
        json,
        force,
        std::io::IsTerminal::is_terminal(&std::io::stdin()),
    ) {
        ShutdownConfirmationPlan::JsonError => {
            // A missing consent is missing input: the JSON run prints the
            // one-line error document on stderr and exits 2, stdout empty.
            crate::json_out::print_json_error(
                "action_required",
                "confirmation_required",
                "Stopping background services needs consent in non-interactive mode. Pass --force to stop them without asking.",
            );
            2
        }
        ShutdownConfirmationPlan::TtyError => {
            // Missing input: the confirmation needs a terminal, or --force
            // supplies the consent.
            eprintln!(
                "Error: Shutdown requires confirmation in an interactive terminal. Use \"eukhe shutdown --force\"."
            );
            2
        }
        ShutdownConfirmationPlan::Prompt => {
            if !prompt_yes_no(
                "Stop every agent and background service? Active work will be interrupted.",
            ) {
                // A declined confirmation cancels before anything started.
                eprintln!("Canceled.");
                return 130;
            }
            run_shutdown_converging(json, force, root)
        }
        ShutdownConfirmationPlan::None => run_shutdown_converging(json, force, root),
    }
}

/// TS `runShutdownAllConverging`: run the planned actions, then (with
/// `force`) sweep residuals until the listener set quiets down.
fn run_shutdown_converging(json: bool, force: bool, root: &DaemonStateRoot) -> i32 {
    let mut report = StopReport::default();
    let mut handled_pids: std::collections::HashSet<u32> = std::collections::HashSet::new();

    let daemons: Vec<DaemonInfo> = discover_daemons(root)
        .into_iter()
        .filter(|daemon| !super::is_worker_socket_path(&daemon.socket_path))
        .collect();
    let mut actions = plan_shutdown_all(&daemons, force);
    actions.sort_by_key(|action| action.kind);

    for action in actions {
        let socket = &action.daemon.socket_path;
        let pid = action.daemon.pid;
        let outcome = if let Some(pid) = pid.filter(|pid| handled_pids.contains(pid)) {
            remove_socket_file(socket);
            StopOutcome::Reaped(format!("background service already stopped (pid {pid})"))
        } else {
            // A socket that started answering after discovery must go
            // through graceful shutdown, never straight to unlink or kill.
            let kind = if matches!(
                action.kind,
                ReapActionKind::RemoveFile | ReapActionKind::Kill
            ) && probe_daemon(socket).reachable
            {
                ReapActionKind::Shutdown
            } else {
                action.kind
            };
            match kind {
                ReapActionKind::Skip => {
                    report.record(
                        socket,
                        StopOutcome::Skipped(action.reason.unwrap_or_default()),
                    );
                    continue;
                }
                ReapActionKind::RemoveFile => remove_stale_socket(socket),
                ReapActionKind::Kill => {
                    if let Some(pid) =
                        pid.filter(|pid| is_daemon_process_listening(*pid, socket, root))
                    {
                        verified_force_kill(
                            pid,
                            socket,
                            format!("killed unreachable background service (pid {pid})"),
                            &mut handled_pids,
                        )
                    } else {
                        already_stopped(socket)
                    }
                }
                ReapActionKind::Shutdown => {
                    stop_background_service(socket, pid, &mut handled_pids, force)
                }
            }
        };
        report.record(socket, outcome);
        if force {
            for reason in force_stop_tracked_workers(socket, &root.agent_dir) {
                report.record(socket, StopOutcome::Skipped(reason));
            }
        }
    }

    if force {
        terminate_verified_residuals(
            root,
            &mut report.actions,
            &mut report.reasons,
            &handled_pids,
        );
    }

    // The exit code follows the failures in both output modes (TS sets
    // process.exitCode = 1 for any failed stop).
    let code = i32::from(!report.reasons.is_empty());
    if json {
        let write_code = crate::json_out::print_result(&report.shutdown_report());
        return code.max(write_code);
    }
    print_report(
        &report.actions,
        &report.reasons,
        "stopped",
        "failed ",
        Sgr::Red,
    );
    code
}

fn already_stopped(socket: &Path) -> StopOutcome {
    remove_socket_file(socket);
    StopOutcome::Reaped("background service already stopped".to_string())
}

/// Stop one daemon gracefully, escalating only with `force` (TS
/// `stopBackgroundService`).
fn stop_background_service(
    socket_path: &Path,
    pid: Option<u32>,
    handled_pids: &mut std::collections::HashSet<u32>,
    force: bool,
) -> StopOutcome {
    if shutdown_daemon(socket_path, force) {
        if let Some(pid) = pid {
            handled_pids.insert(pid);
        }
        return StopOutcome::Reaped(format!(
            "stopped background service{}",
            pid.map_or_default(|pid| format!(" (pid {pid})"))
        ));
    }
    if !probe_daemon(socket_path).reachable {
        return already_stopped(socket_path);
    }
    let Some(pid) = pid else {
        return StopOutcome::Skipped("still listening but no pid to kill".to_string());
    };
    if !force {
        return StopOutcome::Skipped("did not stop gracefully; retry with --force".to_string());
    }
    verified_force_kill(
        pid,
        socket_path,
        format!("force-killed unresponsive background service (pid {pid})"),
        handled_pids,
    )
}

/// Verified force-kill for one daemon (the supervisor-side contract the
/// worker-side `stop_tracked_process` already implements): the pid joins
/// `handled_pids` and the socket file is removed only on confirmed death --
/// a daemon that survives SIGKILL is reported as failed, with its socket
/// file deliberately kept so the invisible listener stays discoverable
/// for the `--force` residual sweep and the doctor's re-probe.
fn verified_force_kill(
    pid: u32,
    socket_path: &Path,
    success_action: String,
    handled_pids: &mut std::collections::HashSet<u32>,
) -> StopOutcome {
    if !force_kill_daemon(pid) {
        return StopOutcome::Skipped(format!(
            "could not safely stop daemon (pid {pid}); it survived SIGKILL"
        ));
    }
    handled_pids.insert(pid);
    remove_socket_file(socket_path);
    StopOutcome::Reaped(success_action)
}

/// Ask the daemon to stop and confirm it actually stopped listening: the ack
/// alone is not proof, so success is reported only once the socket stops
/// accepting connections (TS `shutdownDaemon`).
fn shutdown_daemon(socket_path: &Path, force: bool) -> bool {
    let reached = super::probe_socket(
        socket_path,
        crate::daemon_command::HELLO_TIMEOUT_MS,
        async |client, mut events| {
            let shutdown = DaemonCommand::Shutdown {
                id: None,
                force: Some(force),
                if_idle: None,
                rest: serde_json::Map::default(),
            };
            // The daemon may stop before it answers; the connectivity
            // check below is the source of truth.
            let _ = crate::daemon_command::request(&client, &mut events, shutdown, 1_500).await;
        },
    );
    if !reached {
        return false;
    }

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        if !probe_daemon(socket_path).reachable {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

/// `promptYesNo`: empty or anything-but-yes resolves false (default No).
/// The question renders on stderr; stdout stays the answer's stream.
pub(crate) fn prompt_yes_no(message: &str) -> bool {
    use std::io::Write as _;
    eprint!("{message} [y/N] ");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    if std::io::stdin().read_line(&mut answer).is_err() {
        return false;
    }
    let normalized = answer.trim().to_ascii_lowercase();
    normalized == "y" || normalized == "yes"
}

/// One acted-on service in the JSON reports (TS prints the socket path
/// first, then the action, or the reason on failure).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ActionEntry<'a> {
    socket_path: &'a str,
    action: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReasonEntry<'a> {
    socket_path: &'a str,
    reason: &'a str,
}

/// The reap JSON report (TS prints `{reaped, skipped}` in that order).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReapReport<'a> {
    reaped: Vec<ActionEntry<'a>>,
    skipped: Vec<ReasonEntry<'a>>,
}

/// The shutdown JSON report (TS prints `{stopped, failed}` in that order).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ShutdownReport<'a> {
    stopped: Vec<ActionEntry<'a>>,
    failed: Vec<ReasonEntry<'a>>,
}

fn action_entries(rows: &[(String, String)]) -> Vec<ActionEntry<'_>> {
    rows.iter()
        .map(|(socket_path, action)| ActionEntry {
            socket_path,
            action,
        })
        .collect()
}

fn reason_entries(rows: &[(String, String)]) -> Vec<ReasonEntry<'_>> {
    rows.iter()
        .map(|(socket_path, reason)| ReasonEntry {
            socket_path,
            reason,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verified_force_kill_reports_confirmed_death_and_removes_the_socket() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let socket_path = tmp.path().join("daemon.sock");
        std::fs::write(&socket_path, b"").expect("create the socket file");
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn a sleep child");
        let pid = child.id();
        let mut handled_pids = std::collections::HashSet::new();

        let outcome = verified_force_kill(
            pid,
            &socket_path,
            "killed unreachable background service".to_string(),
            &mut handled_pids,
        );

        match outcome {
            StopOutcome::Reaped(action) => {
                assert_eq!(action, "killed unreachable background service");
            }
            StopOutcome::Skipped(reason) => panic!("expected a reaped outcome, got {reason}"),
        }
        // Only the confirmed death joins the handled set and unlinks the
        // socket (the contract this helper enforces).
        assert!(handled_pids.contains(&pid));
        assert!(
            !socket_path.exists(),
            "a confirmed death removes the socket file"
        );
        let _ = child.wait();
    }

    #[test]
    fn shutdown_report_json_pins_the_failure_shape() {
        // Every failure path funnels into this report (TS prints
        // `{stopped, failed}`); the shape is the `--json` contract, so a
        // survived SIGKILL must surface as a `failed` reason entry.
        let mut outcomes = StopReport::default();
        outcomes.record(
            Path::new("/tmp/r6-shape.sock"),
            StopOutcome::Skipped(
                "could not safely stop daemon (pid 4242); it survived SIGKILL".to_string(),
            ),
        );
        let report = serde_json::from_str::<serde_json::Value>(
            &crate::json_out::json_document(&outcomes.shutdown_report())
                .expect("the report serializes"),
        )
        .expect("well-formed JSON");
        assert_eq!(
            report,
            serde_json::json!({
                "stopped": [],
                "failed": [
                    {
                        "socketPath": "/tmp/r6-shape.sock",
                        "reason": "could not safely stop daemon (pid 4242); it survived SIGKILL"
                    }
                ]
            })
        );
    }
}
