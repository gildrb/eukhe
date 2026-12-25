use super::command::command_plane;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonCommandPlane {
  Session,
  Control,
}

#[must_use]
pub fn is_session_plane_daemon_command(command_type: &str) -> bool {
  command_plane(command_type) == DaemonCommandPlane::Session
}

#[cfg(test)]
#[path = "plane_tests.rs"]
mod tests;
