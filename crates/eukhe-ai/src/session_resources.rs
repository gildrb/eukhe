use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use crate::utils::diagnostics::Thrown;

pub type SessionResourceCleanup = Arc<dyn Fn(Option<&str>) -> Result<(), Thrown> + Send + Sync>;

static SESSION_RESOURCE_CLEANUPS: LazyLock<Mutex<Vec<SessionResourceCleanup>>> =
  LazyLock::new(|| Mutex::new(Vec::new()));

fn cleanups() -> std::sync::MutexGuard<'static, Vec<SessionResourceCleanup>> {
  SESSION_RESOURCE_CLEANUPS
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
}

pub fn register_session_resource_cleanup(
  cleanup: SessionResourceCleanup,
) -> impl Fn() + Send + Sync + 'static {
  {
    let mut registered = cleanups();
    if !registered.iter().any(|entry| Arc::ptr_eq(entry, &cleanup)) {
      registered.push(Arc::clone(&cleanup));
    }
  }
  move || cleanups().retain(|entry| !Arc::ptr_eq(entry, &cleanup))
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("Failed to cleanup session resources")]
pub struct SessionResourceCleanupError {
  pub errors: Vec<Thrown>,
}

/// # Errors
pub fn cleanup_session_resources(
  session_id: Option<&str>,
) -> Result<(), SessionResourceCleanupError> {
  let snapshot: Vec<SessionResourceCleanup> = cleanups().clone();
  let errors: Vec<Thrown> = snapshot
    .iter()
    .filter_map(|cleanup| cleanup(session_id).err())
    .collect();
  if errors.is_empty() {
    Ok(())
  } else {
    Err(SessionResourceCleanupError { errors })
  }
}
