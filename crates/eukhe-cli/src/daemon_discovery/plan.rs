use std::collections::HashMap;

use super::{DaemonInfo, DaemonStatus};

/// One planned action for a discovered daemon (TS `ReapAction`).
/// Declaration order is shutdown execution priority. Equal kinds keep
/// discovery order, including the default service first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ReapActionKind {
  Shutdown,
  RemoveFile,
  Kill,
  Skip,
}

#[derive(Debug, Clone)]
pub(crate) struct ReapAction<'a> {
  pub kind: ReapActionKind,
  pub daemon: &'a DaemonInfo,
  pub reason: Option<String>,
}

impl<'a> ReapAction<'a> {
  fn new(daemon: &'a DaemonInfo, kind: ReapActionKind) -> Self {
    Self {
      daemon,
      kind,
      reason: None,
    }
  }

  fn skip(daemon: &'a DaemonInfo, reason: impl Into<String>) -> Self {
    Self {
      daemon,
      kind: ReapActionKind::Skip,
      reason: Some(reason.into()),
    }
  }
}

/// What `doctor --fix` may do with each discovered daemon (pure; TS
/// `planReap`). Only clearly-safe targets are touched: orphaned socket
/// files, and reachable idle daemons on non-default sockets. The default
/// daemon, and any daemon with live sessions, are never touched.
pub(crate) fn plan_reap(daemons: &[DaemonInfo], force: bool) -> Vec<ReapAction<'_>> {
  let mut pid_counts: HashMap<u32, usize> = HashMap::new();
  for pid in daemons.iter().filter_map(|daemon| daemon.pid) {
    *pid_counts.entry(pid).or_default() += 1;
  }
  daemons
    .iter()
    .map(|daemon| {
      if daemon.status == DaemonStatus::OrphanFile {
        return ReapAction::new(daemon, ReapActionKind::RemoveFile);
      }
      if daemon.is_default {
        return ReapAction::skip(daemon, "default background service");
      }
      if daemon.status == DaemonStatus::Unreachable {
        let Some(pid) = daemon.pid.filter(|_| force) else {
          return ReapAction::skip(
            daemon,
            r#"unreachable; use "eukhe shutdown --force" to stop it"#,
          );
        };
        if pid_counts[&pid] > 1 {
          return ReapAction::skip(
            daemon,
            format!("unreachable; pid {pid} also backs another daemon, not killing"),
          );
        }
        return ReapAction::new(daemon, ReapActionKind::Kill);
      }
      if daemon.session_count != Some(0) {
        let count = daemon
          .session_count
          .map_or_else(|| "unknown".to_string(), |count| count.to_string());
        return ReapAction::skip(daemon, format!("has {count} session(s)"));
      }
      ReapAction::new(daemon, ReapActionKind::Shutdown)
    })
    .collect()
}

/// What `shutdown` does with each discovered daemon (pure; TS
/// `planShutdownAll`): orphan files go, unreachable ones only with `force`,
/// everything reachable is asked to stop.
pub(crate) fn plan_shutdown_all(daemons: &[DaemonInfo], force: bool) -> Vec<ReapAction<'_>> {
  daemons
    .iter()
    .map(|daemon| {
      if daemon.status == DaemonStatus::OrphanFile {
        return ReapAction::new(daemon, ReapActionKind::RemoveFile);
      }
      if daemon.status != DaemonStatus::Unreachable {
        return ReapAction::new(daemon, ReapActionKind::Shutdown);
      }
      if daemon.pid.is_none() {
        return if force {
          ReapAction::new(daemon, ReapActionKind::RemoveFile)
        } else {
          ReapAction::skip(daemon, "has unreachable workers; use --force to kill")
        };
      }
      if force {
        ReapAction::new(daemon, ReapActionKind::Kill)
      } else {
        ReapAction::skip(daemon, "unreachable; use --force to kill")
      }
    })
    .collect()
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;

/// The confirmation decision for `shutdown` (TS `planShutdownConfirmation`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShutdownConfirmationPlan {
  None,
  Prompt,
  JsonError,
  TtyError,
}

pub(crate) fn plan_shutdown_confirmation(
  daemon_count: usize,
  json: bool,
  force: bool,
  stdin_is_tty: bool,
) -> ShutdownConfirmationPlan {
  if daemon_count == 0 || force {
    return ShutdownConfirmationPlan::None;
  }
  if json {
    return ShutdownConfirmationPlan::JsonError;
  }
  if stdin_is_tty {
    ShutdownConfirmationPlan::Prompt
  } else {
    ShutdownConfirmationPlan::TtyError
  }
}
