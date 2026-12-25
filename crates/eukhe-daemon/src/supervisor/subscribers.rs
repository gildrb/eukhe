use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;

/// One session-event client line, serialized once (trailing newline
/// included) and shared by every subscriber the publish reaches.
pub(crate) type EventLine = Arc<Vec<u8>>;

/// Frame `json` as one client line: the worker's own bytes ride through
/// unparsed.
pub(crate) fn event_line(mut json: Vec<u8>) -> EventLine {
  json.push(b'\n');
  Arc::new(json)
}

/// One connection's subscription state: the session list (the routing
/// index's per-connection view) and the bounded queue its targeted frames
/// ride. Every dispatch path that mutated the old `attached` vec takes
/// this handle; the methods keep the registry and the session list
/// consistent in one direction (the list may briefly lead the registry on
/// attach and lag it on detach, so disconnect cleanup — which walks the
/// list — always covers the registry).
pub(crate) struct ClientSubscriptions {
  connection_id: String,
  sessions: Mutex<Vec<String>>,
  queue: mpsc::Sender<EventLine>,
}

impl ClientSubscriptions {
  pub(crate) fn new(connection_id: String, queue: mpsc::Sender<EventLine>) -> Arc<Self> {
    Arc::new(Self {
      connection_id,
      sessions: Mutex::new(Vec::new()),
      queue,
    })
  }

  /// The attached-session list (pause bookkeeping, detach-on-disconnect
  /// routing): the registry may lag this list momentarily, never lead it.
  pub(crate) fn session_ids(&self) -> Vec<String> {
    self.sessions.lock().unwrap().clone()
  }

  /// Run one route on this connection's behalf. A watch route ends with
  /// its requester: when the connection closes (the connection loop
  /// drops this queue's receiver), the route future is dropped and the
  /// answer is `None` — its reply slot leaves the worker's pending map
  /// and the worker drops the parked wait. Every other class runs to its
  /// own end (`Some`).
  pub(crate) async fn unless_requester_gone<F: Future>(
    &self,
    route: F,
    admission: crate::backpressure::RouteAdmission,
  ) -> Option<F::Output> {
    if admission != crate::backpressure::RouteAdmission::Watch {
      return Some(route.await);
    }
    tokio::select! {
        output = route => Some(output),
        () = self.queue.closed() => None,
    }
  }

  pub(crate) fn contains(&self, active_session_id: &str) -> bool {
    self
      .sessions
      .lock()
      .unwrap()
      .iter()
      .any(|id| id == active_session_id)
  }

  /// Attach: the session list first (the routing superset), then the
  /// registry — the registry insertion is the delivery boundary, the
  /// same point TS flips `attachedActiveSessionIds` before writing
  /// `session_attached`.
  pub(crate) fn attach(&self, registry: &SessionSubscribers, active_session_id: &str) {
    {
      let mut sessions = self.sessions.lock().unwrap();
      if !sessions.iter().any(|id| id == active_session_id) {
        sessions.push(active_session_id.to_string());
      }
    }
    registry.register(active_session_id, &self.connection_id, self.queue.clone());
  }

  /// Detach: the registry first (delivery stops at the detach instant),
  /// then the session list.
  pub(crate) fn detach(&self, registry: &SessionSubscribers, active_session_id: &str) {
    registry.unregister(active_session_id, &self.connection_id);
    self
      .sessions
      .lock()
      .unwrap()
      .retain(|id| id != active_session_id);
  }

  /// Add this connection to a second registry for `active_session_id`
  /// (the editors'), leaving the session list as it is: the session list
  /// of the connection's attach covers it, so a disconnect's
  /// [`Self::detach_all`] on that registry clears it.
  pub(crate) fn subscribe(&self, registry: &SessionSubscribers, active_session_id: &str) {
    registry.register(active_session_id, &self.connection_id, self.queue.clone());
  }

  /// Take this connection out of a second registry for
  /// `active_session_id`.
  pub(crate) fn unsubscribe(&self, registry: &SessionSubscribers, active_session_id: &str) {
    registry.unregister(active_session_id, &self.connection_id);
  }

  /// The stale-id rebind of a second registry: a subscription under
  /// `selector` moves to `current` in one step.
  pub(crate) fn rebind_subscription(
    &self,
    registry: &SessionSubscribers,
    selector: &str,
    current: &str,
  ) {
    if registry.contains(selector, &self.connection_id) {
      registry.move_subscription(selector, current, &self.connection_id, self.queue.clone());
    }
  }

  /// The stale-id rebind seam: the connection keeps exactly its prior
  /// attached-ness under the current id. The registry's id move is atomic
  /// (one lock spans the unregister and the register, so no publish sees
  /// both or neither), then the session list follows. Returns whether it
  /// was attached (the caller's binding-notice gate).
  pub(crate) fn rebind(
    &self,
    registry: &SessionSubscribers,
    selector: &str,
    current: &str,
  ) -> bool {
    let was_attached = self.contains(selector);
    if was_attached {
      registry.move_subscription(selector, current, &self.connection_id, self.queue.clone());
      let mut sessions = self.sessions.lock().unwrap();
      sessions.retain(|id| id != selector);
      if !sessions.iter().any(|id| id == current) {
        sessions.push(current.to_string());
      }
    }
    was_attached
  }

  /// Disconnect: every list entry's registry subscription goes (the
  /// list is the superset, so a momentary attach-in-flight cannot leak),
  /// then the caller routes the worker-side detaches as before.
  pub(crate) fn detach_all(&self, registry: &SessionSubscribers) {
    for active_session_id in self.sessions.lock().unwrap().clone() {
      registry.unregister(&active_session_id, &self.connection_id);
    }
  }
}

/// One subscriber's queue, with the one-line-per-stall-cycle loss flag.
struct Subscriber {
  queue: mpsc::Sender<EventLine>,
  logged_full: bool,
}

/// The delivery outcome the publisher must surface: connections whose
/// queue dropped the frame this publish (a stall-cycle transition).
#[derive(Default)]
pub(crate) struct PublishOutcome {
  pub(crate) delivered: usize,
  pub(crate) lagged: Vec<String>,
}

/// The send-time routing index: session id -> connection id -> queue.
pub(crate) struct SessionSubscribers {
  sessions: Mutex<HashMap<String, HashMap<String, Subscriber>>>,
}

impl SessionSubscribers {
  pub(crate) fn new() -> Self {
    Self {
      sessions: Mutex::new(HashMap::new()),
    }
  }

  fn register(&self, active_session_id: &str, connection_id: &str, queue: mpsc::Sender<EventLine>) {
    let mut sessions = self.sessions.lock().unwrap();
    sessions
      .entry(active_session_id.to_string())
      .or_default()
      .insert(
        connection_id.to_string(),
        Subscriber {
          queue,
          logged_full: false,
        },
      );
  }

  fn unregister(&self, active_session_id: &str, connection_id: &str) {
    let mut sessions = self.sessions.lock().unwrap();
    if let Some(subscribers) = sessions.get_mut(active_session_id) {
      subscribers.remove(connection_id);
      if subscribers.is_empty() {
        sessions.remove(active_session_id);
      }
    }
  }

  /// Whether `connection_id` is subscribed to `active_session_id`.
  fn contains(&self, active_session_id: &str, connection_id: &str) -> bool {
    self
      .sessions
      .lock()
      .unwrap()
      .get(active_session_id)
      .is_some_and(|subscribers| subscribers.contains_key(connection_id))
  }

  /// Move one connection's subscription between session ids atomically
  /// (the rebind seam): a publisher never observes the connection under
  /// both ids or neither.
  fn move_subscription(
    &self,
    from: &str,
    to: &str,
    connection_id: &str,
    queue: mpsc::Sender<EventLine>,
  ) {
    let mut sessions = self.sessions.lock().unwrap();
    if let Some(subscribers) = sessions.get_mut(from) {
      subscribers.remove(connection_id);
      if subscribers.is_empty() {
        sessions.remove(from);
      }
    }
    sessions.entry(to.to_string()).or_default().insert(
      connection_id.to_string(),
      Subscriber {
        queue,
        logged_full: false,
      },
    );
  }

  /// The send-time delivery pass: enqueue to every attached connection
  /// under the registry lock. A full queue drops the frame and the
  /// stall-cycle transition is returned for the daemon log; a closed
  /// queue prunes its entry (the receiver left; its cleanup either ran
  /// or lost the race, and the prune is the backstop).
  pub(crate) fn publish(&self, active_session_id: &str, line: &EventLine) -> PublishOutcome {
    let mut outcome = PublishOutcome::default();
    let mut sessions = self.sessions.lock().unwrap();
    let Some(subscribers) = sessions.get_mut(active_session_id) else {
      return outcome;
    };
    subscribers.retain(|connection_id, subscriber| {
      match subscriber.queue.try_send(Arc::clone(line)) {
        Ok(()) => {
          outcome.delivered += 1;
          subscriber.logged_full = false;
          true
        }
        Err(mpsc::error::TrySendError::Full(_)) => {
          if !subscriber.logged_full {
            subscriber.logged_full = true;
            outcome.lagged.push(connection_id.clone());
          }
          true
        }
        Err(mpsc::error::TrySendError::Closed(_)) => false,
      }
    });
    if subscribers.is_empty() {
      sessions.remove(active_session_id);
    }
    outcome
  }
}

#[cfg(test)]
#[path = "subscribers_tests.rs"]
mod tests;
