/// A client launcher waits this long for a spawned supervisor to greet.
pub const DAEMON_STARTUP_TIMEOUT_MS: u64 = 30_000;

/// An attached client relaunches a lost supervisor this soon after the
/// loss, at the latest.
pub const CLIENT_RELAUNCH_WITHIN_MS: u64 = 60_000;

/// A worker checks its supervisor's socket this often.
pub const WORKER_SUPERVISOR_CHECK_MS: u64 = 5_000;

/// The extra time a worker gives a lost supervisor after the latest moment
/// a relaunched supervisor answers (it makes the window five minutes).
pub const WORKER_LOST_EXIT_SLACK_MS: u64 = 205_000;
