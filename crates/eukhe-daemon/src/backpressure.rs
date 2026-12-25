use eukhe_types::daemon::DaemonErrorInfo;

use crate::protocol::{response_failure, DaemonResponse};

pub(crate) const WORKER_INFLIGHT_CAPACITY: usize = 128;

pub(crate) const EVENT_RING_CAPACITY: usize = 4096;

pub(crate) const TARGETED_EVENT_QUEUE_CAPACITY: usize = 4096;

pub(crate) const CLIENT_OUTBOUND_CAPACITY: usize = 32 * 1024;
const _: () = assert!(CLIENT_OUTBOUND_CAPACITY > WORKER_INFLIGHT_CAPACITY);

pub(crate) const CLIENT_DISPATCH_CONCURRENCY: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RouteAdmission {
  ClientRequest,
  SupervisorInternal,
  Control,
  Watch,
}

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
