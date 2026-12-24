use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use eukhe_bend::wire::NAT_MAX;
use eukhe_types::daemon::timing::WORKER_SUPERVISOR_CHECK_MS;

use crate::work_gate::{orphan_decision, orphan_exit, OrphanExit};
use crate::worker::{lock_core, Worker, WORKER_SUPERVISOR_LOST_EXIT_MS_ENV};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);

fn lost_exit_ms() -> u64 {
  lost_exit_ms_from(
    std::env::var(WORKER_SUPERVISOR_LOST_EXIT_MS_ENV)
      .ok()
      .as_deref(),
  )
}

fn lost_exit_ms_from(raw: Option<&str>) -> u64 {
  raw
    .and_then(|raw| raw.parse::<f64>().ok())
    .filter(|value| value.is_finite() && *value >= 0.0)
    .map_or_else(
      || crate::timeouts::derived().worker_lost_exit_default_ms,
      |value| value as u64,
    )
}

async fn supervisor_reachable(socket: &Path) -> bool {
  crate::socket::can_connect(socket, CONNECT_TIMEOUT).await
}

pub(crate) fn start(worker: Arc<Worker>) {
  tokio::spawn(async move {
    monitor(worker).await;
  });
}

async fn monitor(worker: Arc<Worker>) {
  let window_ms = Some(lost_exit_ms()).filter(|window| *window <= NAT_MAX);
  let check = Duration::from_millis(WORKER_SUPERVISOR_CHECK_MS);
  let mut checks = tokio::time::interval_at(tokio::time::Instant::now() + check, check);
  checks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
  let mut absent_since: Option<tokio::time::Instant> = None;
  loop {
    checks.tick().await;
    if worker.core.lock().unwrap().shutdown_requested
      || worker.supervisor_claims.load(Ordering::SeqCst) > 0
    {
      absent_since = None;
      continue;
    }
    if supervisor_reachable(&worker.config.supervisor_socket_path).await {
      absent_since = None;
      continue;
    }
    let since = *absent_since.get_or_insert_with(tokio::time::Instant::now);
    let work = worker.session_work().await;
    let absent_ms = u64::try_from(since.elapsed().as_millis())
      .unwrap_or(u64::MAX)
      .min(NAT_MAX);
    if orphan_decision(window_ms, absent_ms, work).0 {
      match try_leave_orphaned(&worker).await {
        Ok(exit) => {
          eprintln!(
                        "eukhe-daemon worker: supervisor {} unreachable for {}s; orphaned worker exits ({exit:?})",
                        worker.config.supervisor_socket_path.display(),
                        since.elapsed().as_secs()
                    );
          std::process::exit(0);
        }
        Err(error) => {
          tracing::error!(
              %error,
              "orphan exit recovery record failed; refusing to exit without durable evidence"
          );
          absent_since = None;
        }
      }
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HandoverCause {
  Orphaned,
  Replaced,
}

impl HandoverCause {
  fn operation(self) -> &'static str {
    match self {
      Self::Orphaned => "orphaned",
      Self::Replaced => "handover",
    }
  }
}

/// # Errors
pub(crate) async fn hand_over(worker: &Worker, cause: HandoverCause) -> anyhow::Result<()> {
  worker.record_recovery(true, cause.operation())?;
  worker.close_listener_then_cleanup_socket().await;
  Ok(())
}

async fn begin_orphan_exit(worker: &Worker) -> OrphanExit {
  lock_core(&worker.core).shutdown_requested = true;
  orphan_exit(worker.session_work().await)
}

async fn execute_orphan_exit(worker: &Worker, exit: OrphanExit) -> anyhow::Result<()> {
  match exit {
    OrphanExit::Close => {
      worker.record_recovery(false, "shutdown")?;
      worker.close_hosted_session().await;
      worker.close_listener_then_cleanup_socket().await;
    }
    OrphanExit::Handover => hand_over(worker, HandoverCause::Orphaned).await?,
  }
  Ok(())
}

pub(crate) async fn try_leave_orphaned(worker: &Worker) -> anyhow::Result<OrphanExit> {
  let exit = begin_orphan_exit(worker).await;
  if let Err(error) = execute_orphan_exit(worker, exit).await {
    lock_core(&worker.core).shutdown_requested = false;
    return Err(error);
  }
  Ok(exit)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn lost_exit_window_parses_the_ts_contract() {
    let parsed = [
      None,
      Some("garbage"),
      Some("-1"),
      Some("NaN"),
      Some("0"),
      Some("15000"),
      Some("15000.5"),
    ]
    .map(lost_exit_ms_from);
    let default = crate::timeouts::derived().worker_lost_exit_default_ms;
    assert_eq!(
      parsed,
      [default, default, default, default, 0, 15_000, 15_000]
    );
  }

  #[test]
  fn the_orphan_decision_crosses_the_core() {
    use crate::work_gate::Work;
    assert_eq!(
      orphan_decision(Some(15_000), 30_000, Work::Ongoing),
      (true, OrphanExit::Handover)
    );
    assert_eq!(
      orphan_decision(Some(15_000), 29_999, Work::Ongoing),
      (false, OrphanExit::Handover)
    );
    assert_eq!(
      orphan_decision(Some(15_000), 15_000, Work::Idle),
      (true, OrphanExit::Close)
    );
    assert_eq!(
      orphan_decision(None, NAT_MAX, Work::Idle),
      (false, OrphanExit::Close)
    );
  }
}
