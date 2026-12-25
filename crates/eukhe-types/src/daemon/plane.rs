use super::command::command_plane;

/// The plane one command type belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonCommandPlane {
  /// Serves one session; valid on a direct worker peer link.
  Session,
  /// Supervisor-owned; never valid on a direct worker peer link.
  Control,
}

/// TS `isSessionPlaneDaemonCommand`.
#[must_use]
pub fn is_session_plane_daemon_command(command_type: &str) -> bool {
  command_plane(command_type) == DaemonCommandPlane::Session
}

#[cfg(test)]
#[path = "plane_tests.rs"]
mod tests;
