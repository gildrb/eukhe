#![allow(
  clippy::large_futures,
  clippy::too_many_lines,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]
#![cfg(unix)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eukhe_core::execution::kernel::provisioner::{
  IpythonKernelProvisioner, IpythonKernelProvisionerOptions,
};
use eukhe_core::execution::kernel::shared::{ExecuteOptions, ExecuteStatus};
use eukhe_core::execution::kernel::state_snapshot::snapshot_path_in;

#[path = "support/executable_script.rs"]
mod executable_script;
#[path = "support/kernel_runtime.rs"]
mod kernel_runtime;
use executable_script::write_executable_script;
use kernel_runtime::kernel_python;

fn counting_gated_kernel(
  dir: &std::path::Path,
  python: &std::path::Path,
  count: &std::path::Path,
  gates: &std::path::Path,
) -> PathBuf {
  let wrapper = dir.join("counting-gated-python");
  write_executable_script(
        &wrapper,
        &format!(
            "#!/bin/sh\nn=$(($(wc -c < '{}')))\necho $$ > '{}'.pid$n\nprintf x >> '{}'\nwhile [ ! -f '{}'/gate$n ] && [ -d '{}' ]; do sleep 0.05; done\nexec '{}' \"$@\"\n",
            count.display(),
            count.display(),
            count.display(),
            gates.display(),
            gates.display(),
            python.display()
        ),
        0o700,
    );
  wrapper
}

fn starts(count: &std::path::Path) -> u64 {
  count.metadata().map_or(0, |m| m.len())
}

fn spawned_pid(count: &std::path::Path, n: u64) -> u32 {
  let mut pid_file = count.as_os_str().to_owned();
  pid_file.push(format!(".pid{n}"));
  std::fs::read_to_string(&pid_file)
    .unwrap()
    .trim()
    .parse()
    .unwrap()
}

#[tokio::test]
async fn stale_publisher_cannot_clear_a_newer_startup_memo() {
  let python = kernel_python();
  let dir = tempfile::TempDir::new().unwrap();
  let count = dir.path().join("starts");
  std::fs::write(&count, "").unwrap();
  let gates = dir.path().join("gates");
  std::fs::create_dir_all(&gates).unwrap();
  let wrapped = counting_gated_kernel(dir.path(), &python, &count, &gates);
  let provisioner = IpythonKernelProvisioner::new(
    dir.path(),
    IpythonKernelProvisionerOptions {
      python: Some(wrapped),
      ..Default::default()
    },
  );
  let doomed = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.ensure(None, None).await }
  });
  tokio::time::timeout(Duration::from_secs(30), async {
    while starts(&count) == 0 {
      tokio::task::yield_now().await;
    }
  })
  .await
  .expect("the fixture interpreter spawned");
  provisioner.kill();
  let newer = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.ensure(None, None).await }
  });
  std::fs::write(gates.join("gate0"), "").unwrap();
  let settled = tokio::time::timeout(Duration::from_secs(30), doomed)
    .await
    .expect("the doomed boot settled")
    .unwrap();
  assert!(
    settled.is_err(),
    "a kill before publication must not deliver a kernel"
  );
  std::fs::write(gates.join("gate1"), "").unwrap();
  let late = tokio::time::timeout(Duration::from_secs(30), provisioner.ensure(None, None))
    .await
    .expect("the late ask settled")
    .unwrap();
  let newer = tokio::time::timeout(Duration::from_secs(30), newer)
    .await
    .expect("the newer ask settled")
    .unwrap()
    .unwrap();
  assert_eq!(
    starts(&count),
    2,
    "the doomed boot and the newer one; a stale clear must not arm a duplicate"
  );
  for manager in [&late, &newer] {
    let result = manager
      .execute("1 + 1", ExecuteOptions::default())
      .await
      .unwrap();
    assert_eq!(result.status, ExecuteStatus::Ok);
  }
}

#[tokio::test]
async fn kill_during_boot_leaves_no_resident_kernel() {
  let python = kernel_python();
  let dir = tempfile::TempDir::new().unwrap();
  let count = dir.path().join("starts");
  std::fs::write(&count, "").unwrap();
  let gates = dir.path().join("gates");
  std::fs::create_dir_all(&gates).unwrap();
  let wrapped = counting_gated_kernel(dir.path(), &python, &count, &gates);
  let provisioner = IpythonKernelProvisioner::new(
    dir.path(),
    IpythonKernelProvisionerOptions {
      python: Some(wrapped),
      ..Default::default()
    },
  );
  let boot = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.ensure(None, None).await }
  });
  tokio::time::timeout(Duration::from_secs(30), async {
    while starts(&count) == 0 {
      tokio::task::yield_now().await;
    }
  })
  .await
  .expect("the fixture interpreter spawned");
  provisioner.kill();
  std::fs::write(gates.join("gate0"), "").unwrap();
  let settled = tokio::time::timeout(Duration::from_secs(30), boot)
    .await
    .expect("the doomed boot settled")
    .unwrap();
  assert!(
    settled.is_err(),
    "a kill before publication must not deliver a kernel"
  );
  assert!(
    provisioner.manager().is_none(),
    "no kernel may park after a kill"
  );
  assert!(!provisioner.has_running_kernel());
  std::fs::write(gates.join("gate1"), "").unwrap();
  let fresh = tokio::time::timeout(Duration::from_secs(30), provisioner.ensure(None, None))
    .await
    .expect("the next ensure booted fresh")
    .unwrap();
  let result = fresh
    .execute("1 + 1", ExecuteOptions::default())
    .await
    .unwrap();
  assert_eq!(result.status, ExecuteStatus::Ok);
  assert_eq!(
    starts(&count),
    2,
    "the doomed boot and the fresh boot, nothing else"
  );
}

#[tokio::test]
async fn dispose_during_boot_settles_it_without_parking() {
  let python = kernel_python();
  let dir = tempfile::TempDir::new().unwrap();
  let count = dir.path().join("starts");
  std::fs::write(&count, "").unwrap();
  let gates = dir.path().join("gates");
  std::fs::create_dir_all(&gates).unwrap();
  let wrapped = counting_gated_kernel(dir.path(), &python, &count, &gates);
  let provisioner = IpythonKernelProvisioner::new(
    dir.path(),
    IpythonKernelProvisionerOptions {
      python: Some(wrapped),
      ..Default::default()
    },
  );
  let boot = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.ensure(None, None).await }
  });
  tokio::time::timeout(Duration::from_secs(30), async {
    while starts(&count) == 0 {
      tokio::task::yield_now().await;
    }
  })
  .await
  .expect("the fixture interpreter spawned");
  let dispose = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.dispose(None).await }
  });
  for _ in 0..5 {
    tokio::task::yield_now().await;
  }
  std::fs::write(gates.join("gate0"), "").unwrap();
  let settled = tokio::time::timeout(Duration::from_secs(30), boot)
    .await
    .expect("the disposed boot settled")
    .unwrap();
  assert!(
    settled.is_err(),
    "the disposed provisioner must reject the boot"
  );
  tokio::time::timeout(Duration::from_secs(30), dispose)
    .await
    .expect("dispose waited the boot it owned")
    .unwrap();
  assert!(
    provisioner.manager().is_none(),
    "no kernel may park into a disposed provisioner"
  );
  assert!(!provisioner.has_running_kernel());
  let error = provisioner
    .ensure(None, None)
    .await
    .expect_err("a disposed provisioner rejects new boots");
  assert!(error.to_string().contains("disposed"));
  assert_eq!(
    starts(&count),
    1,
    "exactly one interpreter: the disposed boot, no duplicates"
  );
}

#[tokio::test]
async fn kill_during_the_re_armed_boot_leaves_no_resident_kernel() {
  let python = kernel_python();
  let dir = tempfile::TempDir::new().unwrap();
  let count = dir.path().join("starts");
  std::fs::write(&count, "").unwrap();
  let gates = dir.path().join("gates");
  std::fs::create_dir_all(&gates).unwrap();
  let wrapped = counting_gated_kernel(dir.path(), &python, &count, &gates);
  let provisioner = IpythonKernelProvisioner::new(
    dir.path(),
    IpythonKernelProvisionerOptions {
      python: Some(wrapped),
      ..Default::default()
    },
  );
  let progress: eukhe_core::execution::kernel::bootstrap::KernelBootstrapProgressHandler =
    Arc::new(|_| panic!("progress callback panic"));
  let error = tokio::time::timeout(
    Duration::from_secs(5),
    provisioner.ensure(Some(progress), None),
  )
  .await
  .expect("panicked startup settled")
  .expect_err("panicked callback must not report success");
  assert!(format!("{error:#}").contains("kernel startup task failed"));
  assert_eq!(
    starts(&count),
    0,
    "the panicked boot spawned no interpreter"
  );
  let re_armed = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.ensure(None, None).await }
  });
  tokio::time::timeout(Duration::from_secs(30), async {
    while starts(&count) == 0 {
      tokio::task::yield_now().await;
    }
  })
  .await
  .expect("the re-armed interpreter spawned");
  provisioner.kill();
  std::fs::write(gates.join("gate0"), "").unwrap();
  let settled = tokio::time::timeout(Duration::from_secs(30), re_armed)
    .await
    .expect("the doomed re-armed boot settled")
    .unwrap();
  assert!(
    settled.is_err(),
    "a kill before publication must not deliver a kernel"
  );
  assert!(provisioner.manager().is_none());
  assert!(!provisioner.has_running_kernel());
  std::fs::write(gates.join("gate1"), "").unwrap();
  let fresh = tokio::time::timeout(Duration::from_secs(30), provisioner.ensure(None, None))
    .await
    .expect("the next ensure booted fresh")
    .unwrap();
  let result = fresh
    .execute("1 + 1", ExecuteOptions::default())
    .await
    .unwrap();
  assert_eq!(result.status, ExecuteStatus::Ok);
  assert_eq!(
    starts(&count),
    2,
    "the doomed re-armed boot and the fresh boot, nothing else"
  );
}

#[tokio::test]
async fn doomed_settle_keeps_the_newer_boot_listener_state() {
  let python = kernel_python();
  let dir = tempfile::TempDir::new().unwrap();
  let count = dir.path().join("starts");
  std::fs::write(&count, "").unwrap();
  let gates = dir.path().join("gates");
  std::fs::create_dir_all(&gates).unwrap();
  let wrapped = counting_gated_kernel(dir.path(), &python, &count, &gates);
  let provisioner = IpythonKernelProvisioner::new(
    dir.path(),
    IpythonKernelProvisionerOptions {
      python: Some(wrapped),
      ..Default::default()
    },
  );
  let doomed = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.ensure(None, None).await }
  });
  tokio::time::timeout(Duration::from_secs(30), async {
    while starts(&count) == 0 {
      tokio::task::yield_now().await;
    }
  })
  .await
  .expect("the fixture interpreter spawned");
  let a_stages: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
  let a_progress: eukhe_core::execution::kernel::bootstrap::KernelBootstrapProgressHandler = {
    let a_stages = Arc::clone(&a_stages);
    Arc::new(move |message| a_stages.lock().unwrap().push(message.to_string()))
  };
  let a_joiner = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.ensure(Some(a_progress), None).await }
  });
  tokio::time::timeout(Duration::from_secs(30), async {
    while a_stages.lock().unwrap().is_empty() {
      tokio::task::yield_now().await;
    }
  })
  .await
  .expect("the doomed generation's joiner replayed A's stage");
  provisioner.kill();
  let (stage_tx, stage_rx) = tokio::sync::oneshot::channel();
  let stage_tx = Arc::new(Mutex::new(Some(stage_tx)));
  let b_stages: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
  let progress_b: eukhe_core::execution::kernel::bootstrap::KernelBootstrapProgressHandler = {
    let b_stages = Arc::clone(&b_stages);
    Arc::new(move |message| {
      b_stages.lock().unwrap().push(message.to_string());
      if let Some(tx) = stage_tx.lock().unwrap().take() {
        let _ = tx.send(message.to_string());
      }
    })
  };
  let newer = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.ensure(Some(progress_b), None).await }
  });
  let first_stage = tokio::time::timeout(Duration::from_secs(30), stage_rx)
    .await
    .expect("the newer boot reached its first stage")
    .expect("stage signal");
  assert_eq!(first_stage, "Starting Python kernel...");
  std::fs::write(gates.join("gate0"), "").unwrap();
  let settled = tokio::time::timeout(Duration::from_secs(30), doomed)
    .await
    .expect("the doomed boot settled")
    .unwrap();
  assert!(
    settled.is_err(),
    "a boot doomed by kill() must settle as a failure"
  );
  let (replay_tx, replay_rx) = tokio::sync::oneshot::channel();
  let replay_tx = Arc::new(Mutex::new(Some(replay_tx)));
  let progress_c: eukhe_core::execution::kernel::bootstrap::KernelBootstrapProgressHandler =
    Arc::new(move |message| {
      if let Some(tx) = replay_tx.lock().unwrap().take() {
        let _ = tx.send(message.to_string());
      }
    });
  let joiner = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.ensure(Some(progress_c), None).await }
  });
  let replayed = tokio::time::timeout(Duration::from_secs(5), replay_rx)
    .await
    .expect("a late joiner must replay the active boot's stage")
    .expect("replay signal");
  assert_eq!(replayed, "Starting Python kernel...");
  assert_eq!(
    *a_stages.lock().unwrap(),
    vec!["Starting Python kernel...".to_string()],
    "the killed generation's listener must not hear the newer boot"
  );
  assert_eq!(
        *b_stages.lock().unwrap(),
        vec![
            "Starting Python kernel...".to_string(),
            "Starting Python kernel...".to_string(),
        ],
        "the arming caller hears its own stage twice (fan-out + boot-local, the pre-existing main shape) and never the killed boot's stale replay first"
    );
  let a_settled = tokio::time::timeout(Duration::from_secs(30), a_joiner)
    .await
    .expect("the doomed generation's joiner settled")
    .unwrap();
  assert!(
    a_settled.is_err(),
    "a joiner of a killed boot must settle as a failure"
  );
  std::fs::write(gates.join("gate1"), "").unwrap();
  let manager = tokio::time::timeout(Duration::from_secs(30), newer)
    .await
    .expect("the newer boot settled")
    .unwrap()
    .unwrap();
  tokio::time::timeout(Duration::from_secs(30), joiner)
    .await
    .expect("the joiner settled")
    .unwrap()
    .unwrap();
  let result = manager
    .execute("1 + 1", ExecuteOptions::default())
    .await
    .unwrap();
  assert_eq!(result.status, ExecuteStatus::Ok);
  assert_eq!(
    starts(&count),
    2,
    "the doomed boot and the newer boot, nothing else"
  );
}

fn flaky_first_kernel(
  dir: &std::path::Path,
  python: &std::path::Path,
  count: &std::path::Path,
  flip: &std::path::Path,
  fail_gate: &std::path::Path,
) -> PathBuf {
  let wrapper = dir.join("flaky-first-python");
  write_executable_script(
        &wrapper,
        &format!(
            "#!/bin/sh\nprintf x >> '{}'\nif [ -f '{}' ]; then exec '{}' \"$@\"; fi\nwhile [ ! -f '{}' ] && [ -d '{}' ]; do sleep 0.05; done\nexit 1\n",
            count.display(),
            flip.display(),
            python.display(),
            fail_gate.display(),
            dir.display(),
        ),
        0o700,
    );
  wrapper
}

#[tokio::test]
async fn kill_during_the_retry_backoff_pins_the_spawn_count() {
  let python = kernel_python();
  let dir = tempfile::TempDir::new().unwrap();
  let count = dir.path().join("starts");
  std::fs::write(&count, "").unwrap();
  let flip = dir.path().join("flipped");
  let fail_gate = dir.path().join("fail-gate");
  let wrapped = flaky_first_kernel(dir.path(), &python, &count, &flip, &fail_gate);
  let provisioner = IpythonKernelProvisioner::new(
    dir.path(),
    IpythonKernelProvisionerOptions {
      python: Some(wrapped),
      ..Default::default()
    },
  );
  let doomed = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.ensure(None, None).await }
  });
  tokio::time::timeout(Duration::from_secs(30), async {
    while starts(&count) == 0 {
      tokio::task::yield_now().await;
    }
  })
  .await
  .expect("the first attempt spawned");
  provisioner.kill();
  std::fs::write(&fail_gate, "").unwrap();
  std::fs::write(&flip, "").unwrap();
  let newer = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.ensure(None, None).await }
  });
  let manager = tokio::time::timeout(Duration::from_secs(30), newer)
    .await
    .expect("the newer boot settled")
    .unwrap()
    .unwrap();
  let settled = tokio::time::timeout(Duration::from_secs(30), doomed)
    .await
    .expect("the doomed boot settled")
    .unwrap();
  assert!(settled.is_err(), "a killed boot settles as a failure");
  let result = manager
    .execute("1 + 1", ExecuteOptions::default())
    .await
    .unwrap();
  assert_eq!(result.status, ExecuteStatus::Ok);
  assert_eq!(
    starts(&count),
    2,
    "the failed attempt and the newer boot, nothing else"
  );
}

#[tokio::test]
async fn doomed_boot_does_not_report_unavailable_skills() {
  let python = kernel_python();
  let dir = tempfile::TempDir::new().unwrap();
  let count = dir.path().join("starts");
  std::fs::write(&count, "").unwrap();
  let gates = dir.path().join("gates");
  std::fs::create_dir_all(&gates).unwrap();
  let wrapped = counting_gated_kernel(dir.path(), &python, &count, &gates);
  let reported: Arc<Mutex<Vec<eukhe_core::execution::kernel::bootstrap::UnavailablePythonSkills>>> =
    Arc::new(Mutex::new(Vec::new()));
  let on_unavailable_skills = {
    let reported = Arc::clone(&reported);
    Arc::new(
      move |errors: &eukhe_core::execution::kernel::bootstrap::UnavailablePythonSkills| {
        reported.lock().unwrap().push(errors.clone());
      },
    ) as eukhe_core::execution::kernel::provisioner::UnavailableSkillsCallback
  };
  let provisioner = IpythonKernelProvisioner::new(
    dir.path(),
    IpythonKernelProvisionerOptions {
      python: Some(wrapped),
      python_skills: vec![
        eukhe_core::execution::kernel::bootstrap::KernelPythonSkill {
          name: "doomed-broken-skill".to_string(),
          import_name: "doomed_broken_skill".to_string(),
          package_path: PathBuf::from("/nonexistent/skill"),
          pyproject_path: PathBuf::from("/nonexistent/skill/pyproject.toml"),
        },
      ],
      on_unavailable_skills: Some(on_unavailable_skills),
      ..Default::default()
    },
  );
  let doomed = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.ensure(None, None).await }
  });
  tokio::time::timeout(Duration::from_secs(30), async {
    while starts(&count) == 0 {
      tokio::task::yield_now().await;
    }
  })
  .await
  .expect("the fixture interpreter spawned");
  provisioner.kill();
  let newer = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.ensure(None, None).await }
  });
  tokio::time::timeout(Duration::from_secs(30), async {
    while starts(&count) < 2 {
      tokio::task::yield_now().await;
    }
  })
  .await
  .expect("the newer boot's interpreter spawned");
  std::fs::write(gates.join("gate0"), "").unwrap();
  let settled = tokio::time::timeout(Duration::from_secs(30), doomed)
    .await
    .expect("the doomed boot settled")
    .unwrap();
  assert!(settled.is_err(), "a killed boot settles as a failure");
  std::fs::write(gates.join("gate1"), "").unwrap();
  let manager = tokio::time::timeout(Duration::from_secs(30), newer)
    .await
    .expect("the newer boot settled")
    .unwrap()
    .unwrap();
  let result = manager
    .execute("1 + 1", ExecuteOptions::default())
    .await
    .unwrap();
  assert_eq!(result.status, ExecuteStatus::Ok);
  let reported = reported.lock().unwrap().clone();
  assert_eq!(
    reported.len(),
    1,
    "only the live generation reports unavailable skills: {reported:?}"
  );
  assert_eq!(
    reported[0],
    vec![(
      "doomed_broken_skill".to_string(),
      "No module named 'doomed_broken_skill'".to_string(),
    )],
    "the live boot's broken-import report"
  );
}

#[tokio::test]
async fn a_killed_then_disposed_boot_never_flushes_the_snapshot() {
  let python = kernel_python();
  let dir = tempfile::TempDir::new().unwrap();
  let count = dir.path().join("starts");
  std::fs::write(&count, "").unwrap();
  let gates = dir.path().join("gates");
  std::fs::create_dir_all(&gates).unwrap();
  let wrapped = counting_gated_kernel(dir.path(), &python, &count, &gates);
  let snapshot = snapshot_path_in(dir.path());
  std::fs::write(&snapshot, "SENTINEL").unwrap();
  let provisioner = IpythonKernelProvisioner::new(
    dir.path(),
    IpythonKernelProvisionerOptions {
      python: Some(wrapped),
      snapshot_dir: Some(dir.path().to_path_buf()),
      ..Default::default()
    },
  );
  let doomed = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.ensure(None, None).await }
  });
  tokio::time::timeout(Duration::from_secs(30), async {
    while starts(&count) == 0 {
      tokio::task::yield_now().await;
    }
  })
  .await
  .expect("the fixture interpreter spawned");
  provisioner.kill();
  let dispose = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.dispose(None).await }
  });
  for _ in 0..5 {
    tokio::task::yield_now().await;
  }
  std::fs::write(gates.join("gate0"), "").unwrap();
  let settled = tokio::time::timeout(Duration::from_secs(30), doomed)
    .await
    .expect("the doomed boot settled")
    .unwrap();
  assert!(settled.is_err(), "a killed boot settles as a failure");
  tokio::time::timeout(Duration::from_secs(30), dispose)
    .await
    .expect("dispose waits the doomed boot's settle")
    .unwrap();
  let content = std::fs::read_to_string(&snapshot).unwrap_or_default();
  assert_eq!(
    content, "SENTINEL",
    "a killed-then-disposed boot must not flush over the snapshot"
  );
}

#[tokio::test]
async fn dispose_after_a_kill_waits_the_doomed_boot() {
  let python = kernel_python();
  let dir = tempfile::TempDir::new().unwrap();
  let count = dir.path().join("starts");
  std::fs::write(&count, "").unwrap();
  let gates = dir.path().join("gates");
  std::fs::create_dir_all(&gates).unwrap();
  let wrapped = counting_gated_kernel(dir.path(), &python, &count, &gates);
  let provisioner = IpythonKernelProvisioner::new(
    dir.path(),
    IpythonKernelProvisionerOptions {
      python: Some(wrapped),
      ..Default::default()
    },
  );
  let mut doomed = std::pin::pin!(provisioner.ensure(None, None));
  assert!(
    futures::poll!(doomed.as_mut()).is_pending(),
    "the boot is held at its gate"
  );
  tokio::time::timeout(Duration::from_secs(30), async {
    while starts(&count) == 0 {
      tokio::task::yield_now().await;
    }
  })
  .await
  .expect("the fixture interpreter spawned");
  let pid = spawned_pid(&count, 0);
  provisioner.kill();
  assert!(
    eukhe_platform::process::is_process_alive(pid).unwrap(),
    "kill() leaves the unpublished boot's interpreter to its own settle"
  );
  tokio::time::timeout(Duration::from_secs(30), provisioner.dispose(None))
    .await
    .expect("the dispose cancels the held boot instead of waiting its gate");
  let std::task::Poll::Ready(settled) = futures::poll!(doomed.as_mut()) else {
    panic!("dispose returned before the doomed boot settled");
  };
  assert!(settled.is_err(), "a killed boot settles as a failure");
  assert!(
    !eukhe_platform::process::is_process_alive(pid).unwrap(),
    "dispose must wait the killed boot's settle, not skip it"
  );
  #[cfg(target_os = "linux")]
  assert!(
    !std::path::Path::new(&format!("/proc/{pid}")).exists(),
    "the doomed interpreter was reaped before the dispose returned"
  );
}

#[tokio::test]
async fn a_kill_while_the_boot_waits_the_stop_gate_spawns_no_interpreter() {
  let python = kernel_python();
  let dir = tempfile::TempDir::new().unwrap();
  let count = dir.path().join("starts");
  std::fs::write(&count, "").unwrap();
  let gates = dir.path().join("gates");
  std::fs::create_dir_all(&gates).unwrap();
  let wrapped = counting_gated_kernel(dir.path(), &python, &count, &gates);
  let provisioner = IpythonKernelProvisioner::new(
    dir.path(),
    IpythonKernelProvisionerOptions {
      python: Some(wrapped),
      ..Default::default()
    },
  );
  let boot_a = tokio::spawn({
    let provisioner = provisioner.clone();
    async move { provisioner.ensure(None, None).await }
  });
  tokio::time::timeout(Duration::from_secs(30), async {
    while starts(&count) == 0 {
      tokio::task::yield_now().await;
    }
  })
  .await
  .expect("the fixture interpreter spawned");
  let mut stop = std::pin::pin!(provisioner.stop_kernel(None));
  assert!(
    futures::future::poll_immediate(stop.as_mut())
      .await
      .is_none(),
    "the stop armed and is waiting for the boot it targets"
  );
  provisioner.kill();
  let mut boot_b = std::pin::pin!(provisioner.ensure(None, None));
  assert!(
    futures::future::poll_immediate(boot_b.as_mut())
      .await
      .is_none(),
    "the fresh boot armed its memo and is waiting"
  );
  provisioner.kill();
  std::fs::write(gates.join("gate0"), "").unwrap();
  std::fs::write(gates.join("gate1"), "").unwrap();
  let settled_a = tokio::time::timeout(Duration::from_secs(30), boot_a)
    .await
    .expect("the first boot settled")
    .unwrap();
  assert!(settled_a.is_err(), "a killed boot settles as a failure");
  tokio::time::timeout(Duration::from_secs(30), stop.as_mut())
    .await
    .expect("the stop settled");
  let settled_b = tokio::time::timeout(Duration::from_secs(30), boot_b.as_mut())
    .await
    .expect("the queued boot settled");
  let error = format!("{:#}", settled_b.unwrap_err());
  assert!(
    error.contains("killed before start"),
    "the queued boot fails the liveness gate before spawning: {error}"
  );
  assert_eq!(
    starts(&count),
    1,
    "only the first boot's interpreter ever spawns"
  );
}
