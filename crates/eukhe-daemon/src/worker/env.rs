//! The worker<->supervisor process contract: the environment variables the
//! supervisor passes at spawn, and the close reasons a kill carries.

use serde_json::Value;

use crate::protocol::DaemonSessionClosedReason;

/// The close reason one `kill` carries (TS `DaemonSessionClosedReason` at
/// `closeSessionOnce`): the plain client kill is `killed`; a parent's
/// child-close cascade passes `shutdown` or `replaced` through the
/// `rlmCloseReason` rest marker, and the close arms differ exactly like
/// TS — `killed` cancels the session's scheduled jobs and archives the
/// state, `shutdown` keeps the resume entry (the jobs survive for the
/// later wake), `replaced` keeps the plain cron jobs but cancels the RLM
/// heartbeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KillCloseReason {
    Killed,
    Shutdown,
    Replaced,
}

impl KillCloseReason {
    /// The `rlmCloseReason` marker of a child-close cascade (the plain
    /// client kill carries none).
    pub(crate) fn from_payload(payload: &Value) -> Self {
        match payload.get("rlmCloseReason").and_then(Value::as_str) {
            Some("shutdown") => Self::Shutdown,
            Some("replaced") => Self::Replaced,
            _ => Self::Killed,
        }
    }

    /// The wire `session_closed` reason.
    pub(crate) fn session_closed_reason(self) -> DaemonSessionClosedReason {
        match self {
            Self::Killed => DaemonSessionClosedReason::Killed,
            Self::Shutdown => DaemonSessionClosedReason::Shutdown,
            Self::Replaced => DaemonSessionClosedReason::Replaced,
        }
    }

    /// The child-close cascade's reason: the close `kill` routes to each
    /// resident RLM child of the session.
    pub(crate) fn child_close_reason(self) -> crate::rlm_children::ChildCloseReason {
        match self {
            Self::Killed => crate::rlm_children::ChildCloseReason::Killed,
            Self::Shutdown => crate::rlm_children::ChildCloseReason::Shutdown,
            Self::Replaced => crate::rlm_children::ChildCloseReason::Replaced,
        }
    }

    /// Whether the kill's teardown archives the session (TS
    /// `finalizeArchivedWorkerStop`): a shutdown keeps the resume entry
    /// and the scheduled jobs for the later wake.
    pub(crate) fn archives_session(self) -> bool {
        match self {
            Self::Killed | Self::Replaced => true,
            Self::Shutdown => false,
        }
    }

    /// The recovery journal's close operation.
    pub(crate) fn recovery_operation(self) -> &'static str {
        match self {
            Self::Killed => "killed",
            Self::Shutdown => "shutdown",
            Self::Replaced => "replaced",
        }
    }
}
/// TS-parity worker environment variables (`daemon-worker-protocol.ts`).
pub const WORKER_ROLE_ENV: &str = "EUKHE_INTERNAL_DAEMON_WORKER";
pub const WORKER_TOKEN_ENV: &str = "EUKHE_INTERNAL_DAEMON_WORKER_TOKEN";
pub const WORKER_INSTANCE_ID_ENV: &str = "EUKHE_INTERNAL_DAEMON_WORKER_INSTANCE_ID";
pub const WORKER_ACTIVE_SESSION_ID_ENV: &str = "EUKHE_INTERNAL_DAEMON_WORKER_ACTIVE_SESSION_ID";
/// Worker process cwd (the create command's `cwd`).
pub const WORKER_CWD_ENV: &str = "EUKHE_INTERNAL_DAEMON_WORKER_CWD";
pub const WORKER_SUPERVISOR_SOCKET_ENV: &str = "EUKHE_INTERNAL_DAEMON_SUPERVISOR_SOCKET";
pub const WORKER_RECOVERY_JOURNAL_ENV: &str = "EUKHE_INTERNAL_DAEMON_WORKER_RECOVERY_JOURNAL";
/// Scripted-engine script file for faux sessions (integration harness).
pub const WORKER_SCRIPT_ENV: &str = "EUKHE_INTERNAL_DAEMON_WORKER_SCRIPT";
/// Worker socket path (supervisor passes it explicitly).
pub const WORKER_SOCKET_ENV: &str = "EUKHE_INTERNAL_DAEMON_WORKER_SOCKET";
/// Supervisor-lost exit window (ms): a session worker whose supervisor
/// socket stays unreachable for this long exits instead of lingering
/// orphaned (TS `WORKER_SUPERVISOR_LOST_EXIT_MS_ENV` wire parity; the
/// supervisor's environment flows to the workers it spawns).
pub const WORKER_SUPERVISOR_LOST_EXIT_MS_ENV: &str =
    "EUKHE_INTERNAL_WORKER_SUPERVISOR_LOST_EXIT_MS";
