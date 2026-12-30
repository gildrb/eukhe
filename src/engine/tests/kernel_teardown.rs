#![allow(
  clippy::large_futures,
  clippy::too_many_lines,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]

use std::sync::{Mutex, MutexGuard};

#[path = "support/process_watch.rs"]
mod process_watch;
use process_watch::await_process_gone;

#[path = "support/kernel_runtime.rs"]
mod kernel_runtime;
use kernel_runtime::kernel_python;

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn test_lock() -> MutexGuard<'static, ()> {
  TEST_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)
}

async fn started_manager(
  options: eukhe_core::execution::kernel::shared::KernelManagerOptions,
) -> eukhe_core::execution::kernel::manager::ReplKernelManager {
  let bootstrap = options
    .bootstrap_code
    .clone()
    .expect("tests always pass the RLM bootstrap");
  let manager = eukhe_core::execution::kernel::manager::ReplKernelManager::new(options);
  manager
    .start(eukhe_core::execution::kernel::manager::KernelStartOptions::default())
    .await
    .expect("kernel must start");
  let result = manager
    .execute(
      &bootstrap,
      eukhe_core::execution::kernel::shared::ExecuteOptions::default(),
    )
    .await
    .expect("bootstrap execute must not fail");
  assert_eq!(
    result.status,
    eukhe_core::execution::kernel::shared::ExecuteStatus::Ok,
    "rlm runtime bootstrap failed: {}",
    result.stderr
  );
  manager
}

fn test_options() -> eukhe_core::execution::kernel::shared::KernelManagerOptions {
  let python = kernel_python();
  eukhe_core::execution::kernel::shared::KernelManagerOptions {
    python: Some(python),
    cwd: Some(std::env::temp_dir()),
    env: std::collections::HashMap::default(),
    session_id: Some("teardown-test".to_string()),
    host_handlers: eukhe_core::execution::kernel::shared::HostRequestHandlers::default(),
    python_skills: Vec::new(),
    on_background_work_settled: None,
    snapshot: None,
    bootstrap_code: Some(eukhe_core::execution::kernel::bootstrap::build_rlm_bootstrap_code(&[])),
    stderr_log_path: None,
    transport: eukhe_core::execution::kernel::KernelTransport::Local,
    kept_credentials: eukhe_core::execution::kernel::shared::KeptCredentials::default(),
  }
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn manager_drop_kills_the_kernel_process() {
  let _guard = test_lock();
  let options = test_options();
  let manager = started_manager(options).await;
  let pid = manager.process_id().expect("kernel pid");
  drop(manager);
  await_process_gone(pid).await;
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn provisioner_drop_kills_the_kernel_process() {
  let _guard = test_lock();
  let python = kernel_python();
  let options = eukhe_core::execution::kernel::provisioner::IpythonKernelProvisionerOptions {
    python: Some(python),
    ..Default::default()
  };
  let provisioner =
    eukhe_core::execution::kernel::provisioner::IpythonKernelProvisioner::new("/tmp", options);
  let manager = provisioner
    .ensure(None, None)
    .await
    .expect("kernel must boot");
  let pid = manager.process_id().expect("kernel pid");
  drop(manager);
  drop(provisioner);
  await_process_gone(pid).await;
}
