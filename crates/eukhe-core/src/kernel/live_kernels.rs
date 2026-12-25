use std::sync::{Arc, Mutex, Weak};

use crate::kernel::manager::Inner;

type Registry = Mutex<Vec<Weak<Inner>>>;

fn registry() -> &'static Registry {
  static REGISTRY: Registry = Mutex::new(Vec::new());
  &REGISTRY
}

/// Track a kernel from the moment startup begins so cleanup can dispose a
/// kernel that is still booting. Entries are weak: dropping the manager
/// deregisters implicitly even if `remove` was not called.
pub(crate) fn add(inner: &std::sync::Arc<Inner>) {
  let mut entries = crate::kernel::shared::lock(registry());
  entries.retain(|weak| weak.strong_count() > 0);
  if !contains(&entries, inner) {
    entries.push(Arc::downgrade(inner));
  }
}

/// Stop tracking a kernel: teardown or defunct transition.
pub(crate) fn remove(inner: &Inner) {
  let mut entries = crate::kernel::shared::lock(registry());
  entries.retain(|weak| {
    weak.strong_count() == 0
      || !std::ptr::eq(
        Weak::as_ptr(weak).cast::<()>(),
        std::ptr::from_ref(inner).cast::<()>(),
      )
  });
}

fn contains(entries: &[Weak<Inner>], inner: &std::sync::Arc<Inner>) -> bool {
  entries
    .iter()
    .any(|weak| std::ptr::eq(Weak::as_ptr(weak), std::sync::Arc::as_ptr(inner)))
}

/// Flush and tear down every live kernel, discarding individual failures:
/// the shutdown of one wedged kernel must not block the others.
///
/// Mirrors the TS async shutdown handler (`snapshot: true`, no host-request
/// drain) run before process exit.
pub async fn shutdown_all_live_kernels() {
  let snapshots: Vec<std::sync::Arc<Inner>> = {
    let mut entries = crate::kernel::shared::lock(registry());
    entries.retain(|weak| weak.strong_count() > 0);
    entries.iter().filter_map(Weak::upgrade).collect()
  };
  let mut joins = Vec::new();
  for inner in snapshots {
    joins.push(tokio::spawn(async move {
      let _ = inner
        .shutdown_for_cleanup(crate::kernel::shared::KernelShutdownOptions {
          snapshot: true,
          drain_host_requests: false,
        })
        .await;
    }));
  }
  for join in joins {
    let _ = join.await;
  }
}

/// The sessions the registry currently serves.
#[must_use]
pub fn live_kernel_count() -> usize {
  let mut entries = crate::kernel::shared::lock(registry());
  entries.retain(|weak| weak.strong_count() > 0);
  entries.len()
}

#[cfg(test)]
#[path = "live_kernels_tests.rs"]
mod tests;
