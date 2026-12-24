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
mod tests {
  use super::*;

  #[test]
  fn planes_match_ts() {
    for session in [
      "attach",
      "detach",
      "prompt",
      "prompt_and_wait",
      "get_state",
      "get_last_assistant_text",
      "start_side_question",
      "answer_editor_permission",
      "get_ran_effects",
      "get_budget",
      "set_budget",
      "set_budget_limits",
      "add_budget",
      "audit_budget",
      "undo_turn",
      "get_turn_diff",
    ] {
      assert!(is_session_plane_daemon_command(session), "{session}");
    }
    for control in [
      "list",
      "get_direct_worker_transport",
      "create",
      "kill",
      "rename",
      "set_session_name",
      "shutdown",
      "restart",
      "retry_worker",
    ] {
      assert!(!is_session_plane_daemon_command(control), "{control}");
    }
    assert!(!is_session_plane_daemon_command("not_a_command"));
  }
}
