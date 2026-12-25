use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use std::sync::Mutex;

/// One session's durable identity plus its latest known active id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionBinding {
  /// The active session id of the worker that produced this binding.
  pub(crate) active_session_id: String,
  /// The durable session id (the session file's UUID).
  pub(crate) session_id: Option<String>,
  /// The session file path (canonicalized when it exists).
  pub(crate) session_file: Option<String>,
}

/// The remembered bindings, keyed by every file-backed active id ever
/// seen and by the canonical session file. Two maps, one shared binding
/// per session: a supersede (a new worker taking over a session file)
/// repoints the old active id at the new binding, so lookups by either id
/// converge.
#[derive(Default)]
pub(crate) struct SessionBindingTable {
  by_active_id: Mutex<HashMap<String, Arc<SessionBinding>>>,
  by_session_file: Mutex<HashMap<String, Arc<SessionBinding>>>,
}

impl SessionBindingTable {
  pub(crate) fn new() -> Self {
    Self::default()
  }

  /// Record one binding. Returns every superseded active id (all older
  /// ids of the session, sorted) with the new binding when the SAME
  /// durable session (matching session file AND session id) was already
  /// bound to a different worker - the old->new binding events'
  /// trigger. A different session at a reused file path never
  /// supersedes: the old ids must keep their own session's identity
  /// (and keep its unknown-session refusal) instead of silently
  /// rebinding into a foreign session. All older ids repoint at the new
  /// binding, so a client holding any of them converges on the current
  /// identity. A record without a session id (a boot registration
  /// racing the create) carries no identity to match and supersedes
  /// nothing - the create-completion record does.
  pub(crate) fn record(
    &self,
    active_session_id: &str,
    session_id: Option<&str>,
    session_file: Option<&str>,
  ) -> Option<(Vec<String>, Arc<SessionBinding>)> {
    if active_session_id.is_empty() {
      return None;
    }
    let session_file = session_file.filter(|file| !file.is_empty())?;
    let binding = Arc::new(SessionBinding {
      active_session_id: active_session_id.to_string(),
      session_id: session_id.filter(|id| !id.is_empty()).map(str::to_string),
      session_file: Some(canonical_binding_path(session_file)),
    });
    let mut by_active_id = Self::locked(&self.by_active_id);
    let mut by_session_file = Self::locked(&self.by_session_file);
    by_active_id.insert(active_session_id.to_string(), Arc::clone(&binding));
    let file = binding.session_file.as_deref().expect("file-backed");
    let mut superseded_ids: Vec<String> = by_active_id
      .iter()
      .filter(|(_, bound)| {
        bound.session_file.as_deref() == Some(file)
          && bound.session_id.is_some()
          && bound.session_id == binding.session_id
          && bound.active_session_id != binding.active_session_id
      })
      .map(|(id, _)| id.clone())
      .collect();
    superseded_ids.sort();
    by_session_file.insert(file.to_string(), Arc::clone(&binding));
    // The superseded ids keep addressing the session through the new
    // binding: `by_active_id[old] = new`.
    for previous in &superseded_ids {
      by_active_id.insert(previous.clone(), Arc::clone(&binding));
    }
    (!superseded_ids.is_empty()).then_some((superseded_ids, binding))
  }

  /// The binding one active id addresses (the latest binding for its
  /// session when the id was superseded).
  pub(crate) fn binding_for(&self, active_session_id: &str) -> Option<Arc<SessionBinding>> {
    Self::locked(&self.by_active_id)
      .get(active_session_id)
      .cloned()
  }

  /// Forget a session file's binding (the session-delete prune): a file
  /// that no longer exists can never take a successor worker, so every
  /// id still addressing it stays at the unknown-session failure and the
  /// entries drop. The argument is the canonical key `record` stores -
  /// the delete path computes it while the file still exists. Bindings
  /// of live files stay (a stopped worker's session can be re-opened -
  /// that rebind is this table's purpose).
  pub(crate) fn forget_file(&self, session_file: &str) {
    let mut by_active_id = Self::locked(&self.by_active_id);
    let mut by_session_file = Self::locked(&self.by_session_file);
    by_session_file.remove(session_file);
    by_active_id.retain(|_, bound| bound.session_file.as_deref() != Some(session_file));
  }
}

impl SessionBindingTable {
  /// Poisoning-tolerant lock (the supervisor's std-Mutex pattern): the
  /// tables' invariants survive a panic between lock and unlock.
  fn locked<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
  }
}

/// The canonical key for a session file (the registry's comparison rule:
/// canonicalize when the path exists, keep the raw path otherwise).
fn canonical_binding_path(path: &str) -> String {
  Path::new(path).canonicalize().map_or_else(
    |_| path.to_string(),
    |canonical| canonical.to_string_lossy().to_string(),
  )
}

#[cfg(test)]
#[path = "session_bindings_tests.rs"]
mod tests;
