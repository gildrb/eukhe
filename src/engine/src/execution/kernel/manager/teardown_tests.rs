use crate::execution::kernel::shared::{KernelManagerOptions, KernelShutdownOptions};
use crate::execution::kernel::{manager::KernelStartOptions, ReplKernelManager};

/// A kernel that ignores SIGTERM and never answers the shutdown
/// request is killed: the teardown ends with no kernel process alive.
#[cfg(unix)]
#[tokio::test]
async fn teardown_kills_a_kernel_that_ignores_sigterm() {
  use std::os::unix::fs::PermissionsExt;

  let dir = tempfile::TempDir::new().expect("temp dir");
  let pid_file = dir.path().join("kernel.pid");
  let python = dir.path().join("ignores-sigterm");
  std::fs::write(
            &python,
            format!(
                "#!/usr/bin/env python3\nimport json, os, signal, time\nsignal.signal(signal.SIGTERM, signal.SIG_IGN)\nopen({:?}, 'w').write(str(os.getpid()))\nprint(json.dumps({{'event': 'ready', 'protocol': 3, 'python': '3.13.0'}}), flush=True)\ntime.sleep(60)\n",
                pid_file.display().to_string()
            ),
        )
        .expect("write fake kernel");
  std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755))
    .expect("chmod fake kernel");
  let manager = ReplKernelManager::new(KernelManagerOptions {
    python: Some(python),
    ..Default::default()
  });
  manager
    .start(KernelStartOptions::default())
    .await
    .expect("ready handshake");
  let pid: u32 = std::fs::read_to_string(&pid_file)
    .expect("kernel pid")
    .parse()
    .expect("pid number");
  let performed = manager
    .shutdown(KernelShutdownOptions {
      snapshot: false,
      drain_host_requests: false,
    })
    .await
    .expect("shutdown");
  let alive = eukhe_platform::process::is_process_alive(pid).expect("liveness");
  assert_eq!((performed, alive), (true, false));
}
