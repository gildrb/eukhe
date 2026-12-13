//! Mutex access for every lock in this crate.
//!
//! Each critical section only reads or replaces the collections it owns and
//! never runs application code, so a panic in another thread leaves the
//! guarded data consistent: a poisoned mutex is recovered, never propagated.
//! Every lock goes through [`lock`].

use std::sync::{Mutex, MutexGuard, PoisonError};

/// The guard of `mutex`, recovering a poisoned mutex.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
