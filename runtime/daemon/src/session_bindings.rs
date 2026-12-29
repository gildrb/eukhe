use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionBinding {
  pub(crate) active_session_id: String,
  pub(crate) session_id: Option<String>,
  pub(crate) session_file: Option<String>,
}

#[derive(Default)]
pub(crate) struct SessionBindingTable {
  by_active_id: Mutex<HashMap<String, Arc<SessionBinding>>>,
  by_session_file: Mutex<HashMap<String, Arc<SessionBinding>>>,
}

impl SessionBindingTable {
  pub(crate) fn new() -> Self {
    Self::default()
  }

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
    for previous in &superseded_ids {
      by_active_id.insert(previous.clone(), Arc::clone(&binding));
    }
    (!superseded_ids.is_empty()).then_some((superseded_ids, binding))
  }

  pub(crate) fn binding_for(&self, active_session_id: &str) -> Option<Arc<SessionBinding>> {
    Self::locked(&self.by_active_id)
      .get(active_session_id)
      .cloned()
  }

  pub(crate) fn forget_file(&self, session_file: &str) {
    let mut by_active_id = Self::locked(&self.by_active_id);
    let mut by_session_file = Self::locked(&self.by_session_file);
    by_session_file.remove(session_file);
    by_active_id.retain(|_, bound| bound.session_file.as_deref() != Some(session_file));
  }
}

impl SessionBindingTable {
  fn locked<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
  }
}

fn canonical_binding_path(path: &str) -> String {
  Path::new(path).canonicalize().map_or_else(
    |_| path.to_string(),
    |canonical| canonical.to_string_lossy().to_string(),
  )
}

#[cfg(test)]
#[path = "session_bindings_tests.rs"]
mod tests;
