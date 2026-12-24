use std::sync::{Mutex, MutexGuard, PoisonError};

/// The guard of `mutex`, recovering a poisoned mutex.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
