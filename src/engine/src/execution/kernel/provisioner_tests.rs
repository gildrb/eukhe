use super::*;

#[test]
fn only_a_snapshot_with_names_or_a_failed_restore_owes_a_notice() {
  use crate::execution::kernel::state_snapshot::SnapshotSkip;
  let result = |restored: &[&str], failed: &[&str]| RestoreResult {
    restored: restored.iter().map(ToString::to_string).collect(),
    failed: failed
      .iter()
      .map(|name| SnapshotSkip {
        name: (*name).to_string(),
        reason: "boom".to_string(),
      })
      .collect(),
    ..RestoreResult::default()
  };
  // No snapshot on disk: nothing to tell.
  assert_eq!(owed_restore_notice(false, None), None);
  assert_eq!(owed_restore_notice(false, Some(result(&["x"], &[]))), None);
  // A snapshot of a never-used kernel saved no names: nothing was
  // revived and nothing lost, so no "could not be revived" notice.
  assert_eq!(owed_restore_notice(true, Some(result(&[], &[]))), None);
  // A failed restore owes the could-not-be-revived notice.
  assert_eq!(
    owed_restore_notice(true, None),
    Some(RestoreResult::default())
  );
  // Revived or lost names are reported.
  assert_eq!(
    owed_restore_notice(true, Some(result(&["x"], &[]))),
    Some(result(&["x"], &[]))
  );
  assert_eq!(
    owed_restore_notice(true, Some(result(&[], &["y"]))),
    Some(result(&[], &["y"]))
  );
}

#[test]
fn a_spent_stop_arm_releases_only_its_own_boot() {
  let provisioner = IpythonKernelProvisioner::new(
    PathBuf::from("/tmp"),
    IpythonKernelProvisionerOptions::default(),
  );
  let (armed_tx, armed_rx) = tokio::sync::watch::channel(None::<StartupResult>);
  let (other_tx, other_rx) = tokio::sync::watch::channel(None::<StartupResult>);
  drop((armed_tx, other_tx));
  {
    let mut state = provisioner.lock_state();
    state.pending_stop_for_startup = Some(armed_rx.clone());
    release_spent_stop_arm(&mut state, &other_rx);
    assert!(
      state.pending_stop_for_startup.is_some(),
      "an arm armed for a different boot is not spent by this boot's settle"
    );
    release_spent_stop_arm(&mut state, &armed_rx);
    assert!(
      state.pending_stop_for_startup.is_none(),
      "the arm armed for this boot is spent by its settle"
    );
  }
}

#[test]
fn kill_releases_the_stop_arm_armed_for_the_killed_boot() {
  let provisioner = IpythonKernelProvisioner::new(
    PathBuf::from("/tmp"),
    IpythonKernelProvisionerOptions::default(),
  );
  let (memo_tx, memo_rx) = tokio::sync::watch::channel(None::<StartupResult>);
  drop(memo_tx);
  {
    let mut state = provisioner.lock_state();
    state.startup = Some(memo_rx.clone());
    state.pending_stop_for_startup = Some(memo_rx);
  }
  provisioner.kill();
  let state = provisioner.lock_state();
  assert!(state.startup.is_none(), "kill() invalidates the memo");
  assert!(
    state.pending_stop_for_startup.is_none(),
    "kill() releases the stop arm armed for the boot it invalidates"
  );
  assert_eq!(
    state.doomed_startups.len(),
    1,
    "kill() parks the invalidated memo for dispose() to wait"
  );
}

#[test]
fn a_killed_boot_never_takes_the_dispose_teardown() {
  let provisioner = IpythonKernelProvisioner::new(
    PathBuf::from("/tmp"),
    IpythonKernelProvisionerOptions::default(),
  );
  {
    let mut state = provisioner.lock_state();
    state.disposed = true;
    state.dispose_snapshot = true;
  }
  {
    let state = provisioner.lock_state();
    assert_eq!(settle_decision(&state, false), SettleDecision::Kill);
    // A live generation honors the dispose; a live undisposed one
    // parks.
    assert_eq!(settle_decision(&state, true), SettleDecision::Dispose);
  }
  {
    let mut state = provisioner.lock_state();
    state.disposed = false;
  }
  let state = provisioner.lock_state();
  assert_eq!(settle_decision(&state, true), SettleDecision::Publish);
}

#[test]
fn a_doomed_boot_teardown_never_flushes_a_snapshot() {
  let provisioner = IpythonKernelProvisioner::new(
    PathBuf::from("/tmp"),
    IpythonKernelProvisionerOptions::default(),
  );
  let (memo_tx, memo_rx) = tokio::sync::watch::channel(None::<StartupResult>);
  drop(memo_tx);
  {
    let mut state = provisioner.lock_state();
    state.startup = Some(memo_rx.clone());
  }
  let (flushes, gate) = hold_snapshot_flush_gate(&provisioner.inner, &memo_rx);
  assert!(flushes);
  assert!(
    provisioner.lock_state().pending_stop.is_some(),
    "a flushing teardown gates the revival on its own flush"
  );
  assert!(!provisioner
    .lock_state()
    .pending_stop
    .as_ref()
    .is_some_and(|g| *g.borrow()));
  drop(gate);
  // A boot kill() invalidated must never flush: the replacement
  // generation is already restoring the same on-disk payload.
  provisioner.kill();
  {
    let mut state = provisioner.lock_state();
    state.pending_stop = None;
  }
  let (flushes, gate) = hold_snapshot_flush_gate(&provisioner.inner, &memo_rx);
  assert!(!flushes);
  assert!(gate.is_none());
  assert!(
    provisioner.lock_state().pending_stop.is_none(),
    "a doomed teardown installs no gate"
  );
  // A disposed boot keeps the dispose's own policy (dispose does not
  // clear the memo) and gates the same way.
  let (disposed_tx, disposed_rx) = tokio::sync::watch::channel(None::<StartupResult>);
  drop(disposed_tx);
  {
    let mut state = provisioner.lock_state();
    state.startup = Some(disposed_rx.clone());
    state.disposed = true;
  }
  let (flushes, gate) = hold_snapshot_flush_gate(&provisioner.inner, &disposed_rx);
  assert!(flushes);
  assert!(gate.is_some());
  drop(gate);
  {
    let mut state = provisioner.lock_state();
    state.dispose_snapshot = false;
  }
  let (flushes, gate) = hold_snapshot_flush_gate(&provisioner.inner, &disposed_rx);
  assert!(!flushes);
  assert!(gate.is_none());
  let (armed_tx, armed_rx) = tokio::sync::watch::channel(false);
  {
    let mut state = provisioner.lock_state();
    state.dispose_snapshot = true;
    state.pending_stop = Some(armed_rx.clone());
    state.pending_stop_for_startup = Some(disposed_rx.clone());
  }
  let (flushes, gate) = hold_snapshot_flush_gate(&provisioner.inner, &disposed_rx);
  assert!(flushes);
  assert!(
    gate.is_none(),
    "an active stop armed for this boot covers the teardown flush"
  );
  assert!(
    provisioner
      .lock_state()
      .pending_stop
      .as_ref()
      .is_some_and(|g| g.same_channel(&armed_rx)),
    "the active stop's gate survives the teardown decision"
  );
  drop(armed_tx);
  {
    let mut state = provisioner.lock_state();
    state.pending_stop_for_startup = None;
  }
  let (flushes, gate) = hold_snapshot_flush_gate(&provisioner.inner, &disposed_rx);
  assert!(flushes);
  assert!(
    gate.is_some(),
    "a stale settled gate must not suppress the teardown gate"
  );
  assert!(
    !provisioner
      .lock_state()
      .pending_stop
      .as_ref()
      .is_some_and(|g| g.same_channel(&armed_rx)),
    "the stale gate is replaced"
  );
  drop(gate);
}

#[test]
fn boot_concurrency_defaults_and_override() {
  let default = default_kernel_boot_concurrency();
  assert!(default >= 4);
  std::env::set_var("EUKHE_MAX_CONCURRENT_KERNEL_BOOTS", "2");
  assert_eq!(resolve_kernel_boot_concurrency(), 2);
  std::env::set_var("EUKHE_MAX_CONCURRENT_KERNEL_BOOTS", "0");
  assert_eq!(resolve_kernel_boot_concurrency(), default);
  std::env::set_var("EUKHE_MAX_CONCURRENT_KERNEL_BOOTS", "junk");
  assert_eq!(resolve_kernel_boot_concurrency(), default);
  std::env::set_var("EUKHE_MAX_CONCURRENT_KERNEL_BOOTS", "1000");
  assert_eq!(resolve_kernel_boot_concurrency(), 64);
  std::env::remove_var("EUKHE_MAX_CONCURRENT_KERNEL_BOOTS");
}

#[tokio::test]
async fn ensure_rejects_aborted_signal() {
  let provisioner =
    IpythonKernelProvisioner::new("/tmp", IpythonKernelProvisionerOptions::default());
  let error = provisioner
    .ensure(None, Some(AbortSignal::aborted()))
    .await
    .expect_err("aborted startup must reject");
  assert!(error.to_string().contains("aborted"));
}

#[tokio::test]
async fn dispose_then_ensure_fails() {
  let provisioner =
    IpythonKernelProvisioner::new("/tmp", IpythonKernelProvisionerOptions::default());
  provisioner.dispose(None).await;
  let error = provisioner
    .ensure(None, None)
    .await
    .expect_err("disposed provisioner");
  assert!(error.to_string().contains("disposed"));
}

#[test]
fn retryable_failure_classification() {
  assert!(startup_failure_is_retryable(&anyhow!(
    "failed to spawn kernel python /x"
  )));
  assert!(startup_failure_is_retryable(&anyhow!(
    "Kernel did not become ready within 30000ms. stderr tail: ..."
  )));
  assert!(!startup_failure_is_retryable(&anyhow!(
    "Kernel provisioner disposed before start"
  )));
  assert!(!startup_failure_is_retryable(&anyhow!(
    "Kernel provisioner killed before start"
  )));
  assert!(!startup_failure_is_retryable(&anyhow!(
    "Python execution aborted"
  )));
  assert!(!startup_failure_is_retryable(&anyhow!(
    "EUKHE_KERNEL_PYTHON points to /bad, which is not a file"
  )));
  assert!(!startup_failure_is_retryable(&anyhow!(
    "Kernel runtime speaks protocol 2, expected 3. \
             Update eukhe-runtime in the kernel Python (EUKHE_KERNEL_PYTHON) to match this eukhe."
  )));
}

#[tokio::test]
async fn startup_failure_surfaces_cause_and_duration() {
  let options = IpythonKernelProvisionerOptions {
    python: Some(PathBuf::from("/nonexistent/kernel-python-for-test")),
    ..Default::default()
  };
  let provisioner = IpythonKernelProvisioner::new("/tmp", options);
  let error = provisioner
    .ensure(None, None)
    .await
    .expect_err("bogus python must fail");
  let message = format!("{error:#}");
  assert!(
    message.contains("kernel startup failed after "),
    "error must carry the duration: {message}"
  );
  assert!(
    message.contains("ms: "),
    "error must carry the duration unit: {message}"
  );
  assert!(
    message.contains("failed to spawn"),
    "error must carry the spawn cause: {message}"
  );
  // The next ensure() retries fresh rather than rethrowing the memo.
  assert!(provisioner.ensure(None, None).await.is_err());
}

#[tokio::test]
async fn startup_retries_transient_failure() {
  // One retry (the default), so the bogus-python boot fails twice and
  // the backoff (>= 250ms) shows up in the elapsed time.
  let started = std::time::Instant::now();
  let options = IpythonKernelProvisionerOptions {
    python: Some(PathBuf::from("/nonexistent/kernel-python-for-test")),
    ..Default::default()
  };
  let provisioner = IpythonKernelProvisioner::new("/tmp", options);
  assert!(provisioner.ensure(None, None).await.is_err());
  assert!(
    started.elapsed() >= std::time::Duration::from_millis(250),
    "the retry backoff must elapse before the failure surfaces"
  );
}

#[tokio::test]
async fn startup_retry_cancelled_by_dispose() {
  let options = IpythonKernelProvisionerOptions {
    python: Some(PathBuf::from("/nonexistent/kernel-python-for-test")),
    ..Default::default()
  };
  let provisioner = IpythonKernelProvisioner::new("/tmp", options);
  let p = provisioner.clone();
  tokio::spawn(async move {
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    p.dispose(None).await;
  });
  // The boot fails; the dispose cancels any pending retry, so ensure()
  // settles without hanging on the backoff chain.
  let started = std::time::Instant::now();
  let _ = provisioner.ensure(None, None).await;
  assert!(
    started.elapsed() < std::time::Duration::from_secs(5),
    "dispose during retry must cancel the backoff promptly"
  );
}

#[tokio::test]
async fn clone_shares_kernel_state() {
  let provisioner =
    IpythonKernelProvisioner::new("/tmp", IpythonKernelProvisionerOptions::default());
  let clone = provisioner.clone();
  provisioner.dispose(None).await;
  assert!(clone.ensure(None, None).await.is_err());
}

/// The prewarm contract (TS `prewarm(): void this.ensure().catch(() =>
/// {})`): a background boot never surfaces its failure at the call site,
/// and the swallowed failure stays recoverable — the next `ensure()` runs
/// (and surfaces) a fresh attempt, the lazy first-call start.
#[tokio::test]
async fn prewarm_swallows_failure_and_keeps_lazy_fallback() {
  let options = IpythonKernelProvisionerOptions {
    python: Some(PathBuf::from("/nonexistent/kernel-python-for-test")),
    ..Default::default()
  };
  let provisioner = IpythonKernelProvisioner::new("/tmp", options);
  // Returns immediately; the background boot fails on its own.
  provisioner.prewarm();
  // Let the background startup settle into its failure.
  tokio::time::sleep(std::time::Duration::from_millis(300)).await;
  assert!(
    !provisioner.has_running_kernel(),
    "the failed prewarm must not leave a running kernel"
  );
  // The next ensure() surfaces the prewarm's swallowed cause (or a
  // fresh attempt's identical one) instead of hanging on the memo.
  let error = provisioner
    .ensure(None, None)
    .await
    .expect_err("the bogus python must fail ensure too");
  assert!(
    format!("{error:#}").contains("failed to spawn"),
    "ensure must surface the spawn cause: {error:#}"
  );
}

/// A dispose while the kernel still boots (spawned, no ready handshake
/// yet) stops the boot instead of waiting out the 30s ready timeout,
/// and the booting kernel dies with it: a session closed right after
/// its open (a `kill`) no longer waits for its kernel's whole start.
#[cfg(unix)]
#[tokio::test]
async fn dispose_during_the_kernel_start_stops_the_boot() {
  use std::os::unix::fs::PermissionsExt;

  let _kernels = crate::execution::rlm::kernel_test_lock().await;
  let dir = tempfile::TempDir::new().expect("temp dir");
  let pid_file = dir.path().join("kernel.pid");
  let python = dir.path().join("never-ready");
  std::fs::write(
            &python,
            format!(
                "#!/usr/bin/env python3\nimport os, time\nopen({:?}, 'w').write(str(os.getpid()))\ntime.sleep(60)\n",
                pid_file.display().to_string()
            ),
        )
        .expect("write fake kernel");
  std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755))
    .expect("chmod fake kernel");
  let provisioner = IpythonKernelProvisioner::new(
    dir.path(),
    IpythonKernelProvisionerOptions {
      python: Some(python),
      ..Default::default()
    },
  );
  let ensure = provisioner.ensure(None, None);
  tokio::pin!(ensure);
  // The boot runs until its kernel process is up (it never sends the
  // ready line).
  let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
  let pid: u32 = loop {
    tokio::select! {
        booted = &mut ensure => {
            panic!("the boot settled without a ready kernel (ok: {})", booted.is_ok())
        }
        () = tokio::time::sleep(std::time::Duration::from_millis(20)) => {}
    }
    if let Some(pid) = std::fs::read_to_string(&pid_file)
      .ok()
      .and_then(|text| text.parse().ok())
    {
      break pid;
    }
    assert!(
      std::time::Instant::now() < deadline,
      "the fake kernel never started"
    );
  };
  let ((), booted) = tokio::time::timeout(std::time::Duration::from_secs(15), async {
    tokio::join!(provisioner.dispose(None), &mut ensure)
  })
  .await
  .expect("the dispose stops the boot instead of waiting out the ready timeout");
  assert!(booted.is_err(), "a disposed boot yields no kernel");
  let alive = eukhe_platform::process::is_process_alive(pid).expect("liveness");
  assert!(!alive, "the booting kernel died with the dispose");
}

/// A ready kernel that stops reading stdin must not wedge its bootstrap
/// request or the failed boot's shutdown behind a full pipe.
#[cfg(unix)]
#[tokio::test]
async fn nonreading_kernel_fails_bootstrap_without_parking_shutdown() {
  use std::os::unix::fs::PermissionsExt;

  // Its kernel is live in the process-wide registry: the test that
  // shuts every live kernel down must not tear it down mid-boot.
  let _kernels = crate::execution::rlm::kernel_test_lock().await;

  let dir = tempfile::TempDir::new().expect("temp dir");
  let python = dir.path().join("ready-but-not-reading");
  std::fs::write(
            &python,
            "#!/usr/bin/env python3\nimport json, time\nprint(json.dumps({'event': 'ready', 'protocol': 3, 'python': '3.13.0'}), flush=True)\ntime.sleep(30)\n",
        )
        .expect("write fake kernel");
  std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755))
    .expect("chmod fake kernel");
  let provisioner = IpythonKernelProvisioner::new(
    dir.path(),
    IpythonKernelProvisionerOptions {
      python: Some(python),
      python_skills: vec![KernelPythonSkill {
        name: "oversized".into(),
        import_name: "x".repeat(1024 * 1024),
        package_path: dir.path().into(),
        pyproject_path: dir.path().join("pyproject.toml"),
      }],
      ..Default::default()
    },
  );
  let error = tokio::time::timeout(
    std::time::Duration::from_secs(9),
    provisioner.ensure(None, None),
  )
  .await
  .expect("timed out bootstrap must not park during failed-boot cleanup")
  .expect_err("kernel never reads bootstrap");
  assert!(format!("{error:#}").contains("runtime bootstrap did not finish"));
  assert!(!provisioner.has_running_kernel());
}

/// A kernel that answers the ready handshake but never answers the
/// bootstrap execute (the wedged-kernel shape: the frame is lost inside
/// the kernel) fails `ensure` with the bound's message instead of parking
/// forever, tears its kernel down, and does not auto-retry the fatal
/// failure.
#[cfg(unix)]
#[tokio::test]
async fn silent_bootstrap_fails_bounded_and_leaves_no_kernel() {
  use std::os::unix::fs::PermissionsExt;

  const SILENT_BOOTSTRAP_RUNTIME: &str = r#"#!/usr/bin/env python3
import json
import os
import sys

base = os.path.dirname(os.path.abspath(__file__))
with open(os.path.join(base, "starts"), "a") as f:
    f.write("x")
print(json.dumps({"event": "ready", "protocol": 3, "python": "3.13.0"}), flush=True)
for line in sys.stdin:
    try:
        req = json.loads(line)
    except Exception:
        continue
    if req.get("type") == "shutdown":
        print(json.dumps({"event": "done", "id": req.get("id"), "status": "ok"}), flush=True)
        break
"#;

  let _kernels = crate::execution::rlm::kernel_test_lock().await;
  let dir = tempfile::TempDir::new().expect("temp dir");
  let python = dir.path().join("fake-kernel");
  std::fs::write(&python, SILENT_BOOTSTRAP_RUNTIME).expect("write fake runtime");
  std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755))
    .expect("chmod fake runtime");
  let provisioner = IpythonKernelProvisioner::new(
    dir.path(),
    IpythonKernelProvisionerOptions {
      python: Some(python),
      ..Default::default()
    },
  );

  let outcome = tokio::time::timeout(
    std::time::Duration::from_secs(10),
    provisioner.ensure(None, None),
  )
  .await
  .expect("the bounded bootstrap must settle the boot")
  .expect_err("a kernel that never answers the bootstrap must not report success");
  let chain = format!("{outcome:#}");
  assert!(
    chain.contains("Failed to initialize rlm runtime"),
    "{chain}"
  );
  assert!(
    chain.contains(&format!(
      "the runtime bootstrap did not finish within {BOOTSTRAP_EXECUTION_TIMEOUT_MS}ms"
    )),
    "{chain}"
  );
  assert!(
    !provisioner.has_running_kernel(),
    "the failed boot must tear its kernel down"
  );
  assert_eq!(
    std::fs::metadata(dir.path().join("starts")).map_or(0, |m| m.len()),
    1,
    "the fatal classification must not auto-retry the boot"
  );
}
