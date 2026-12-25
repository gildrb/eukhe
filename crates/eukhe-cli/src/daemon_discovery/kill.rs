use std::path::Path;

use eukhe_core::platform::process::{kill_pid, Signal};
use eukhe_types::platform::process::{is_process_alive, process_start_id};

use super::{evaluate_shutdown_quiet_period, DaemonStateRoot, DiscoveredDaemonProcess};

/// How long the residual sweep may run before it declares the listener set
/// stuck (TS `SHUTDOWN_CONVERGENCE_TIMEOUT_MS`).
const SHUTDOWN_CONVERGENCE_TIMEOUT_MS: u128 = 10_000;

/// Verified force-kill (TS `forceKillDaemon`, hardened): SIGTERM, a 1s
/// grace, then SIGKILL, then a poll loop (25ms slices, 1s deadline) that
/// reports the kill only once the process is confirmed gone (zombies count
/// as dead -- [`is_process_alive`]'s lease semantics). TS fires the
/// SIGKILL and returns without verifying; the supervisor-side stop paths
/// here must not claim a stop a D-state process never performed, so the
/// verdict is the divergence.
pub(super) fn force_kill_daemon(pid: u32) -> bool {
  kill_daemon(pid);
  let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
  while std::time::Instant::now() < deadline {
    if !is_alive(pid) {
      return true;
    }
    std::thread::sleep(std::time::Duration::from_millis(50));
  }
  let _ = kill_pid(pid as i32, Signal::Kill);
  let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
  loop {
    if !is_alive(pid) {
      return true;
    }
    if std::time::Instant::now() >= deadline {
      return false;
    }
    std::thread::sleep(std::time::Duration::from_millis(25));
  }
}

pub(super) fn kill_daemon(pid: u32) {
  let _ = kill_pid(pid as i32, Signal::Term);
}

pub(super) fn is_alive(pid: u32) -> bool {
  is_process_alive(pid).unwrap_or(false)
}

/// Remove a socket file if present; false when the unlink fails (TS
/// `removeSocketFile`). Never-touch paths are refused here as the last line
/// of containment, whatever the caller derived.
pub(super) fn remove_socket_file(socket_path: &Path) -> bool {
  if super::is_never_touch(socket_path) {
    return false;
  }
  std::fs::remove_file(socket_path)
    .err()
    .is_none_or(|error| error.kind() == std::io::ErrorKind::NotFound)
}

/// Stop every worker tracked for one supervisor socket and clean up its
/// records (TS `forceStopTrackedWorkers`). Returns the failure reasons.
/// Workers are read from the given agent dir only (the invocation's state
/// root), never the ambient agent dir.
pub(super) fn force_stop_tracked_workers(
  supervisor_socket_path: &Path,
  agent_dir: &Path,
) -> Vec<String> {
  let mut failures = Vec::new();
  for worker in super::find_all_tracked_workers(agent_dir) {
    if worker.supervisor_socket_path != supervisor_socket_path {
      continue;
    }
    if !stop_tracked_process(worker.pid, worker.process_start_id.as_deref()) {
      failures.push(format!("could not safely stop worker (pid {})", worker.pid));
      continue;
    }
    let _ = remove_socket_file(&worker.worker_socket_path);
    let _ = std::fs::remove_file(&worker.descriptor_path);
    let _ = std::fs::remove_file(&worker.recovery_journal_path);
  }
  failures
}

/// Whether process `pid` now is the one `expected_start_id` names: no
/// expected id leaves the gate open, and a pid reused since discovery
/// answers differently.
fn start_id_matches(pid: u32, expected_start_id: Option<&str>) -> bool {
  expected_start_id.is_none_or(|expected| process_start_id(pid).as_deref() == Some(expected))
}

/// Polls in 50ms slices until process `pid`'s start id stops matching
/// `expected_start_id` or one second passes.
fn wait_start_id_gone(pid: u32, expected_start_id: Option<&str>) {
  let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
  while start_id_matches(pid, expected_start_id) && std::time::Instant::now() < deadline {
    std::thread::sleep(std::time::Duration::from_millis(50));
  }
}

/// Identity-gated stop: SIGTERM the worker (it exits keeping its resume
/// entry), then SIGKILL if it hangs (TS `stopTrackedProcess`). The start-id
/// gate defeats pid reuse between discovery and the signal.
pub(super) fn stop_tracked_process(pid: u32, expected_start_id: Option<&str>) -> bool {
  if !is_alive(pid) {
    return true;
  }
  if !start_id_matches(pid, expected_start_id) {
    return false;
  }
  let _ = kill_pid(pid as i32, Signal::Term);
  let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
  while is_alive(pid) && std::time::Instant::now() < deadline {
    std::thread::sleep(std::time::Duration::from_millis(25));
  }
  if !is_alive(pid) {
    return true;
  }
  if !start_id_matches(pid, expected_start_id) {
    return false;
  }
  let _ = kill_pid(pid as i32, Signal::Kill);
  let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
  while is_alive(pid) && std::time::Instant::now() < deadline {
    std::thread::sleep(std::time::Duration::from_millis(25));
  }
  !is_alive(pid)
}

/// The `--force` residual sweep (TS `terminateVerifiedResiduals`): kill
/// whatever product listeners remain in the invocation's state root until
/// the set quiets down or proves stuck; report the survivors as failures.
/// The sweep re-scans with the same root it was given, so daemons in any
/// other root -- or on the never-touch list -- are never candidates.
pub(super) fn terminate_verified_residuals(
  root: &DaemonStateRoot,
  stopped: &mut Vec<(String, String)>,
  failed: &mut Vec<(String, String)>,
  handled_pids: &std::collections::HashSet<u32>,
) {
  let started = std::time::Instant::now();
  let mut previous_signature: Option<String> = None;
  let mut quiet_since: Option<u128> = None;
  loop {
    let listeners = super::scan_listening_daemons(root);
    let now = std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .map_or(0, |elapsed| elapsed.as_millis());
    if listeners.is_empty() {
      previous_signature = None;
      quiet_since = quiet_since.or(Some(now));
      if evaluate_shutdown_quiet_period(now, quiet_since) {
        return;
      }
      std::thread::sleep(std::time::Duration::from_millis(100));
      continue;
    }
    quiet_since = None;
    let signature = listener_signature(&listeners);
    if started.elapsed().as_millis() >= SHUTDOWN_CONVERGENCE_TIMEOUT_MS {
      record_residuals(&listeners, failed, "kept respawning during shutdown");
      return;
    }
    if previous_signature.as_deref() == Some(signature.as_str()) {
      record_residuals(&listeners, failed, "remained after shutdown");
      return;
    }
    previous_signature = Some(signature);
    let mut seen_pids: std::collections::HashSet<u32> = std::collections::HashSet::new();
    for listener in &listeners {
      if !seen_pids.insert(listener.pid) {
        continue;
      }
      let already_reported = handled_pids.contains(&listener.pid);
      if terminate_verified_listener(listener) && !already_reported {
        stopped.push((
          listener.socket_path.display().to_string(),
          format!("stopped residual daemon process (pid {})", listener.pid),
        ));
      }
    }
  }
}

pub(super) fn record_residuals(
  listeners: &[DiscoveredDaemonProcess],
  failed: &mut Vec<(String, String)>,
  reason: &str,
) {
  for listener in listeners {
    let identity = process_start_id(listener.pid).map_or_else(
      || format!("pid {}, process identity unavailable", listener.pid),
      |start_id| format!("pid {}, start {start_id}", listener.pid),
    );
    failed.push((
      listener.socket_path.display().to_string(),
      format!("daemon {reason} ({identity})"),
    ));
  }
}

/// Kill one verified listener (TS `terminateVerifiedListener`): the start-id
/// gate must still name the same process before and after the signal.
pub(super) fn terminate_verified_listener(listener: &DiscoveredDaemonProcess) -> bool {
  let Some(start_id) = process_start_id(listener.pid) else {
    return false;
  };
  let expected = Some(start_id.as_str());
  if !start_id_matches(listener.pid, expected) {
    return false;
  }
  let _ = kill_pid(listener.pid as i32, Signal::Term);
  wait_start_id_gone(listener.pid, expected);
  if start_id_matches(listener.pid, expected) {
    let _ = kill_pid(listener.pid as i32, Signal::Kill);
    wait_start_id_gone(listener.pid, expected);
  }
  !start_id_matches(listener.pid, expected)
}

pub(super) fn listener_signature(listeners: &[DiscoveredDaemonProcess]) -> String {
  let mut parts: Vec<String> = listeners
    .iter()
    .map(|listener| {
      format!(
        "{}:{}:{}",
        listener.pid,
        process_start_id(listener.pid).unwrap_or_else(|| "unknown".to_string()),
        listener.socket_path.display()
      )
    })
    .collect();
  parts.sort();
  parts.join("\n")
}

#[cfg(test)]
#[path = "kill_tests.rs"]
mod tests;
