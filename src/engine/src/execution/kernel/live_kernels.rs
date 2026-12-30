use std::sync::{Arc, Mutex, Weak};

use crate::execution::kernel::manager::Inner;

type Registry = Mutex<Vec<Weak<Inner>>>;

fn registry() -> &'static Registry {
  static REGISTRY: Registry = Mutex::new(Vec::new());
  &REGISTRY
}

pub(crate) fn add(inner: &std::sync::Arc<Inner>) {
  let mut entries = crate::execution::kernel::shared::lock(registry());
  entries.retain(|weak| weak.strong_count() > 0);
  if !contains(&entries, inner) {
    entries.push(Arc::downgrade(inner));
  }
}

pub(crate) fn remove(inner: &Inner) {
  let mut entries = crate::execution::kernel::shared::lock(registry());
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

pub async fn shutdown_all_live_kernels() {
  let snapshots: Vec<std::sync::Arc<Inner>> = {
    let mut entries = crate::execution::kernel::shared::lock(registry());
    entries.retain(|weak| weak.strong_count() > 0);
    entries.iter().filter_map(Weak::upgrade).collect()
  };
  let mut joins = Vec::new();
  for inner in snapshots {
    joins.push(tokio::spawn(async move {
      let _ = inner
        .shutdown_for_cleanup(crate::execution::kernel::shared::KernelShutdownOptions {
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

#[must_use]
pub fn live_kernel_count() -> usize {
  let mut entries = crate::execution::kernel::shared::lock(registry());
  entries.retain(|weak| weak.strong_count() > 0);
  entries.len()
}

#[cfg(test)]
#[path = "live_kernels_tests.rs"]
mod tests;
