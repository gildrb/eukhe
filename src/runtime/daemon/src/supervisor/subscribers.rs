use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::mpsc;

pub(crate) type EventLine = Arc<Vec<u8>>;

pub(crate) fn event_line(mut json: Vec<u8>) -> EventLine {
  json.push(b'\n');
  Arc::new(json)
}

struct Subscription {
  id: String,
  editors: HashMap<String, bool>,
}

impl Subscription {
  fn sync_editor(&self, registry: &SessionSubscribers, client: &ClientSubscriptions) {
    if self.editors.values().any(|editor| *editor) {
      registry.register(&self.id, &client.connection_id, client.queue.clone());
    } else {
      registry.unregister(&self.id, &client.connection_id);
    }
  }
}

pub(crate) struct ClientSubscriptions {
  connection_id: String,
  sessions: Mutex<Vec<Subscription>>,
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
    self
      .sessions
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .map(|session| session.id.clone())
      .collect()
  }

  pub(crate) async fn unless_requester_gone<F: Future>(
    &self,
    route: F,
    admission: crate::transport::backpressure::RouteAdmission,
  ) -> Option<F::Output> {
    if admission != crate::transport::backpressure::RouteAdmission::Watch {
      return Some(route.await);
    }
    tokio::select! {
        output = route => Some(output),
        () = self.queue.closed() => None,
    }
  }

  #[cfg(test)]
  pub(crate) fn contains(&self, active_session_id: &str) -> bool {
    self
      .sessions
      .lock()
      .unwrap()
      .iter()
      .any(|session| session.id == active_session_id)
  }

  pub(crate) fn attach(&self, registry: &SessionSubscribers, active_session_id: &str) {
    let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
    if self.queue.is_closed() {
      return;
    }
    if !sessions
      .iter()
      .any(|session| session.id == active_session_id)
    {
      sessions.push(Subscription {
        id: active_session_id.to_owned(),
        editors: HashMap::new(),
      });
    }
    registry.register(active_session_id, &self.connection_id, self.queue.clone());
  }

  pub(crate) fn detach(&self, registry: &SessionSubscribers, active_session_id: &str) {
    let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
    registry.unregister(active_session_id, &self.connection_id);
    sessions.retain(|session| session.id != active_session_id);
  }

  pub(super) fn attach_as(
    &self,
    registry: &SessionSubscribers,
    editors: &SessionSubscribers,
    active_session_id: &str,
    client_id: &str,
    editor: bool,
  ) -> bool {
    let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
    if self.queue.is_closed() {
      return false;
    }
    if let Some(session) = sessions
      .iter_mut()
      .find(|session| session.id == active_session_id)
    {
      session.editors.insert(client_id.to_owned(), editor);
      session.sync_editor(editors, self);
    } else {
      let session = Subscription {
        id: active_session_id.to_owned(),
        editors: HashMap::from([(client_id.to_owned(), editor)]),
      };
      session.sync_editor(editors, self);
      sessions.push(session);
    }
    registry.register(active_session_id, &self.connection_id, self.queue.clone());
    true
  }

  pub(super) fn detach_as(
    &self,
    registry: &SessionSubscribers,
    editors: &SessionSubscribers,
    active_session_id: &str,
    client_id: &str,
  ) {
    let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
    sessions.retain_mut(|session| {
      if session.id != active_session_id {
        return true;
      }
      session.editors.remove(client_id);
      session.sync_editor(editors, self);
      if session.editors.is_empty() {
        registry.unregister(active_session_id, &self.connection_id);
        return false;
      }
      true
    });
  }

  pub(super) fn take_attachments(
    &self,
    registry: &SessionSubscribers,
    editors: &SessionSubscribers,
  ) -> impl Iterator<Item = (String, impl Iterator<Item = String>)> {
    let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
    for session in &*sessions {
      registry.unregister(&session.id, &self.connection_id);
      editors.unregister(&session.id, &self.connection_id);
    }
    std::mem::take(&mut *sessions)
      .into_iter()
      .map(|session| (session.id, session.editors.into_keys()))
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
    let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(index) = sessions.iter().position(|session| session.id == selector) else {
      return false;
    };
    registry.move_subscription(selector, current, &self.connection_id, self.queue.clone());
    let mut previous = sessions.remove(index);
    if let Some(session) = sessions.iter_mut().find(|session| session.id == current) {
      session.editors.extend(previous.editors);
    } else {
      current.clone_into(&mut previous.id);
      sessions.push(previous);
    }
    true
  }

  pub(crate) fn detach_all(&self, registry: &SessionSubscribers) {
    let sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
    for session in &*sessions {
      registry.unregister(&session.id, &self.connection_id);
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
    let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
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
    let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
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
      .unwrap_or_else(PoisonError::into_inner)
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
    let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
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
    let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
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
