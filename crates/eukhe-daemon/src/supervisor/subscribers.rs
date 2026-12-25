use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;

pub(crate) type EventLine = Arc<Vec<u8>>;

pub(crate) fn event_line(mut json: Vec<u8>) -> EventLine {
  json.push(b'\n');
  Arc::new(json)
}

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

  pub(crate) fn session_ids(&self) -> Vec<String> {
    self.sessions.lock().unwrap().clone()
  }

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

  pub(crate) fn attach(&self, registry: &SessionSubscribers, active_session_id: &str) {
    {
      let mut sessions = self.sessions.lock().unwrap();
      if !sessions.iter().any(|id| id == active_session_id) {
        sessions.push(active_session_id.to_string());
      }
    }
    registry.register(active_session_id, &self.connection_id, self.queue.clone());
  }

  pub(crate) fn detach(&self, registry: &SessionSubscribers, active_session_id: &str) {
    registry.unregister(active_session_id, &self.connection_id);
    self
      .sessions
      .lock()
      .unwrap()
      .retain(|id| id != active_session_id);
  }

  pub(crate) fn subscribe(&self, registry: &SessionSubscribers, active_session_id: &str) {
    registry.register(active_session_id, &self.connection_id, self.queue.clone());
  }

  pub(crate) fn unsubscribe(&self, registry: &SessionSubscribers, active_session_id: &str) {
    registry.unregister(active_session_id, &self.connection_id);
  }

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

  pub(crate) fn detach_all(&self, registry: &SessionSubscribers) {
    for active_session_id in self.sessions.lock().unwrap().clone() {
      registry.unregister(&active_session_id, &self.connection_id);
    }
  }
}

struct Subscriber {
  queue: mpsc::Sender<EventLine>,
  logged_full: bool,
}

#[derive(Default)]
pub(crate) struct PublishOutcome {
  pub(crate) delivered: usize,
  pub(crate) lagged: Vec<String>,
}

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

  fn contains(&self, active_session_id: &str, connection_id: &str) -> bool {
    self
      .sessions
      .lock()
      .unwrap()
      .get(active_session_id)
      .is_some_and(|subscribers| subscribers.contains_key(connection_id))
  }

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
