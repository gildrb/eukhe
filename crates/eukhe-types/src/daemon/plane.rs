//! Daemon command planes (TS `DAEMON_COMMAND_PLANE`): which socket a
//! command belongs on. Session-plane commands address exactly one live
//! session and may travel over a direct worker peer link; control-plane
//! commands belong to the supervisor (roster, lifecycle, restarts) or
//! mutate supervisor-owned state.
//!
//! The command declarations define the routing shared by clients and workers.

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
mod tests {
    use super::*;

    /// The plane assignments the direct-attach path depends on: the session
    /// commands a peer may send, and the control commands it must not.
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
        // Unknown commands never ride a peer link.
        assert!(!is_session_plane_daemon_command("not_a_command"));
    }
}
