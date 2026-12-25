use eukhe_types::daemon::DaemonErrorInfo;

use crate::protocol::{response_failure, DaemonResponse};

/// In-flight requests one worker accepts before its route saturates. Also
/// the bound of the supervisor-to-worker command channel: admission (an
/// in-flight permit) precedes enqueue, so the queue and the in-flight set
/// share this one bound — a wedged writer parks at most this many frames.
///
/// Codex's value for its one-process daemon (`CHANNEL_CAPACITY = 128`):
/// "128 messages should be plenty for an interactive CLI" — the same holds
/// for the one session one of our workers serves.
pub(crate) const WORKER_INFLIGHT_CAPACITY: usize = 128;

/// Capacity of the supervisor's shared client event broadcast ring. The
/// ring's per-receiver drop on lag is the defined backpressure for a slow
/// reader (the supervisor must never block on one client); the connection
/// loop's lag arm makes every drop observable in the daemon log.
pub(crate) const EVENT_RING_CAPACITY: usize = 4096;

/// Capacity of one client connection's targeted session-event queue (the
/// subscriber registry's delivery path). The ring above bounds the
/// broadcast-class window per connection; this bounds the session-event
/// window: a slow reader fills it, drops are logged (one line per stall
/// cycle), and the supervisor never blocks on one client. Same magnitude
/// as the ring so a client receives comparable buffering headroom for
/// each class.
pub(crate) const TARGETED_EVENT_QUEUE_CAPACITY: usize = 4096;

/// Outbound response bundles one client connection may hold before its
/// senders stall. A wedged client (reading nothing) stalls only its own
/// dispatch tasks at this bound — worker slots free as replies arrive, so
/// other clients and workers are unaffected.
///
/// The Codex `WEBSOCKET_OUTBOUND_CHANNEL_CAPACITY = 32 * 1024` mirror:
/// "WebSocket clients can briefly lag behind normal turn output bursts
/// while the writer task is healthy, so give them more headroom than
/// internal channels."
pub(crate) const CLIENT_OUTBOUND_CAPACITY: usize = 32 * 1024;
const _: () = assert!(CLIENT_OUTBOUND_CAPACITY > WORKER_INFLIGHT_CAPACITY);

/// Concurrent dispatch tasks one client connection may run. The
/// connection loop acquires a permit per inbound command BEFORE spawning
/// its dispatch task: once this bound is reached the loop stops reading
/// the client's socket, and the client's own send buffer carries any
/// further input — transport-level flow control instead of unbounded
/// daemon-side task spawn. A healthy connection runs a handful of
/// concurrent commands (a turn, a poll, a streaming list); the bound is
/// generous headroom for one client with many sessions.
pub(crate) const CLIENT_DISPATCH_CONCURRENCY: usize = 64;

/// What a route does about the worker's in-flight bound. Codex's split for
/// the bounded classes: a request answers the explicit overload error
/// immediately (`mod.rs:228-259`), a notification awaits capacity
/// (`mod.rs:265`); control and watches never enter the bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RouteAdmission {
  /// A client's request-shaped command: the route answers the typed
  /// `worker_overloaded` refusal the moment the worker saturates. The
  /// caller retries; the request was never queued, so the retry cannot
  /// duplicate it.
  ClientRequest,
  /// Supervisor-internal traffic (create replay, disconnect cleanup,
  /// deliveries): the route waits for an in-flight slot inside its own
  /// timeout budget and surfaces the existing timeout error if the
  /// budget runs out.
  SupervisorInternal,
  /// Control plane (kill, abort, status, shutdown): no in-flight permit,
  /// never refused. A saturated or wedged worker is still inspected and
  /// stopped within the route's own budget.
  Control,
  /// A long-poll on settlement state (`wait_for_idle`, `prompt_and_wait`,
  /// `wait_for_headless_completion`): no in-flight permit, never refused.
  /// Dropping the route before its reply (a requester that went away)
  /// tells the worker to drop the parked wait.
  Watch,
}

/// The saturated-route refusal a client command answers: typed
/// `worker_overloaded` on the wire, the worker id in the message so a
/// multi-session client knows which session to retry. The id is stamped by
/// the client-facing seam like every worker response's.
pub(crate) fn overloaded_response(command_type: &str, worker_id: &str) -> DaemonResponse {
  response_failure(
    None,
    command_type,
    &format!("Session worker {worker_id} is overloaded; retry later"),
    Some(DaemonErrorInfo::WorkerOverloaded),
  )
}

#[cfg(test)]
#[path = "backpressure_tests.rs"]
mod tests;
