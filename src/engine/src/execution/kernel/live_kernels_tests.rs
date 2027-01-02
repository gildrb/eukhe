use super::*;
use crate::execution::kernel::shared::KernelManagerOptions;

#[tokio::test]
async fn registry_tracks_and_releases_kernels() {
  // Other tests in this process may hold live kernels; the registry
  // is process-wide, so only the deltas are this test's.
  let before = live_kernel_count();
  let manager = crate::execution::kernel::ReplKernelManager::new(KernelManagerOptions::default());
  add(&manager.inner);
  assert_eq!(live_kernel_count(), before + 1);
  // Removing the same pointer deregisters it.
  remove(&manager.inner);
  assert_eq!(live_kernel_count(), before);
  add(&manager.inner);
  drop(manager);
  assert_eq!(
    live_kernel_count(),
    before,
    "weak entry must vanish with the manager"
  );
}
