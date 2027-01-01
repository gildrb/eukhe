use super::{
  describe_failure, lock, Arc, CaptureFreshness, Duration, ExecuteOptions, ExecuteStatus, Inner,
  KernelState, ManifestStat, MemoSlot, Request, RestoreResult, RestoredNamespaceSkip,
  SnapshotResult, SnapshotSkip, Value, DEFAULT_SNAPSHOT_DEBOUNCE_MS, DEFAULT_SNAPSHOT_MAX_BYTES,
  DEFAULT_SNAPSHOT_MAX_VARIABLE_BYTES, REPAIR_STEP_TIMEOUT_MS, RESTORE_EXECUTION_TIMEOUT_MS,
  SNAPSHOT_EXECUTION_TIMEOUT_MS,
};
use crate::execution::kernel::transport::KernelTransport;

const OVER_CAP_SKIP_REASON: &str = "exceeds per-variable snapshot size cap";

const STAT_TIMEOUT: Duration = Duration::from_millis(250);

impl Inner {
  fn state_result(
    &self,
    operation: &str,
    result: anyhow::Result<super::InternalExecuteResult>,
  ) -> Option<super::InternalExecuteResult> {
    match result {
      Ok(reply) if reply.result.status == ExecuteStatus::Ok => return Some(reply),
      Ok(reply) => {
        let failure = if matches!(
          reply.result.status,
          ExecuteStatus::Aborted | ExecuteStatus::Killed
        ) {
          "timed out"
        } else {
          "failed"
        };
        self.append_diagnostic(&format!(
          "state {operation} {failure}: {}",
          describe_failure(&reply.result)
        ));
      }
      Err(error) => self.append_diagnostic(&format!("state {operation} error: {error:#}")),
    }
    None
  }

  fn kernel_path(&self, host: &std::path::Path) -> Option<String> {
    if let KernelTransport::Wrapped(wrapper) = &self.options.transport {
      return wrapper
        .path_map
        .to_sandbox(host)
        .map_err(|error| {
          self.append_diagnostic(&format!("namespace snapshot skipped: {error}"));
        })
        .ok()
        .map(|sandbox| sandbox.to_string_lossy().into_owned());
    }
    Some(host.to_string_lossy().into_owned())
  }

  pub(crate) async fn capture_snapshot(
    self: &Arc<Self>,
    execution_timeout_ms: Option<u64>,
    prune_oversized: bool,
  ) -> Option<SnapshotResult> {
    let cfg = self.options.snapshot.as_ref()?;
    if !self.is_running_state() {
      return None;
    }
    if let Some(fresh) = self.fresh_capture(cfg, prune_oversized).await {
      return Some(fresh);
    }
    let (user_executions_before, epoch_before) = {
      let g = lock(&self.guarded);
      (g.user_executions, g.freshness_epoch)
    };
    let (Some(path), Some(manifest_path)) = (
      self.kernel_path(&cfg.path),
      self.kernel_path(&cfg.manifest_path),
    ) else {
      return None;
    };
    let request = Request::Snapshot {
      path,
      manifest_path,
      max_bytes: cfg.max_bytes.unwrap_or(DEFAULT_SNAPSHOT_MAX_BYTES),
      max_variable_bytes: cfg
        .max_variable_bytes
        .unwrap_or(DEFAULT_SNAPSHOT_MAX_VARIABLE_BYTES),
      prune_oversized,
    };
    let result = self
      .enqueue_request(
        request,
        ExecuteOptions {
          internal: true,
          ..ExecuteOptions::default()
        },
        execution_timeout_ms,
      )
      .await;
    let reply = self.state_result("snapshot", result)?;
    let Some(fields) = &reply.done_fields else {
      self.append_diagnostic("state snapshot failed: no done fields");
      return None;
    };
    let committed = SnapshotResult {
      saved: as_string_array(fields, "saved"),
      skipped: as_reason_array(fields, "skipped"),
      pruned: {
        let pruned = as_string_array(fields, "pruned");
        (!pruned.is_empty()).then_some(pruned)
      },
      bytes: fields.get("bytes").and_then(Value::as_u64).unwrap_or(0),
      path: cfg.path.clone(),
    };
    let capture_sequence = {
      let mut g = lock(&self.guarded);
      g.capture_sequence += 1;
      g.capture_sequence
    };
    self
      .record_capture_freshness(
        cfg,
        &committed,
        user_executions_before,
        epoch_before,
        capture_sequence,
      )
      .await;
    Some(committed)
  }

  fn is_running_state(&self) -> bool {
    lock(&self.guarded).state == KernelState::Running
  }

  async fn fresh_capture(
    self: &Arc<Self>,
    cfg: &crate::execution::kernel::shared::KernelSnapshotConfig,
    prune_oversized: bool,
  ) -> Option<SnapshotResult> {
    let (user_executions, memo) = {
      let g = lock(&self.guarded);
      (g.user_executions, g.capture_freshness.clone())
    };
    let memo = memo?;
    if user_executions != memo.user_executions {
      return None;
    }
    if prune_oversized && memo.live_over_cap {
      return None;
    }
    let current = stats_after_commit(&self.freshness_stat_probe, cfg).await?;
    if current != (memo.payload_stat, memo.manifest_stat) {
      return None;
    }
    {
      let g = lock(&self.guarded);
      if g.freshness_epoch != memo.epoch {
        return None;
      }
    }
    let mut result = memo.result;
    result.pruned = None;
    Some(result)
  }

  async fn record_capture_freshness(
    self: &Arc<Self>,
    cfg: &crate::execution::kernel::shared::KernelSnapshotConfig,
    result: &SnapshotResult,
    user_executions: u64,
    epoch: u64,
    capture_sequence: u64,
  ) {
    let Some((payload_stat, manifest_stat)) =
      stats_after_commit(&self.freshness_stat_probe, cfg).await
    else {
      return;
    };
    let live_over_cap = result.skipped.iter().any(|skip| {
      skip.reason == OVER_CAP_SKIP_REASON
        && !result
          .pruned
          .as_ref()
          .is_some_and(|pruned| pruned.contains(&skip.name))
    });
    let mut g = lock(&self.guarded);
    if g.freshness_epoch == epoch && g.capture_sequence == capture_sequence {
      g.capture_freshness = Some(CaptureFreshness {
        user_executions,
        epoch,
        payload_stat,
        manifest_stat,
        result: result.clone(),
        live_over_cap,
      });
    }
  }

  pub(crate) async fn perform_restore(
    self: &Arc<Self>,
    protocol_repair: bool,
  ) -> Option<RestoreResult> {
    let cfg = self.options.snapshot.clone()?;
    if !protocol_repair {
      let manifest_path = cfg.manifest_path.clone();
      let stat = tokio::task::spawn_blocking(move || manifest_stat_of(&manifest_path))
        .await
        .ok();
      lock(&self.guarded).restored_manifest_stat = stat;
    }
    let path = self.kernel_path(&cfg.path)?;
    let request = Request::Restore {
      path,
      max_bytes: cfg.max_bytes.unwrap_or(DEFAULT_SNAPSHOT_MAX_BYTES),
      max_variable_bytes: cfg
        .max_variable_bytes
        .unwrap_or(DEFAULT_SNAPSHOT_MAX_VARIABLE_BYTES),
    };
    let result = self
      .enqueue_request(
        request,
        ExecuteOptions {
          internal: true,
          protocol_repair,
          ..ExecuteOptions::default()
        },
        Some(if protocol_repair {
          REPAIR_STEP_TIMEOUT_MS
        } else {
          RESTORE_EXECUTION_TIMEOUT_MS
        }),
      )
      .await;
    if !protocol_repair {
      let mut g = lock(&self.guarded);
      g.restore_boot_hold = Some(g.completed_executions);
    }
    let Some(reply) = self.state_result("restore", result) else {
      if !protocol_repair {
        let mut g = lock(&self.guarded);
        g.pending_restore = true;
        g.restore_incomplete = true;
      }
      return None;
    };
    let result = reply
      .done_fields
      .as_ref()
      .map(|fields| (fields, as_reason_array(fields, "failed")));
    if result.is_none() {
      self.append_diagnostic("state restore failed: no done fields");
    }
    {
      let mut g = lock(&self.guarded);
      g.pending_restore = false;
      g.restore_incomplete = !result.as_ref().is_some_and(|(_, failed)| failed.is_empty());
    }
    let (fields, failed) = result?;
    Some(RestoreResult {
      restored: as_string_array(fields, "restored"),
      failed,
      path: cfg.path,
    })
  }

  pub(crate) fn mark_restored_namespace_fresh(self: &Arc<Self>) {
    let mut g = lock(&self.guarded);
    let Some(manifest_stat) = g.restored_manifest_stat.take() else {
      return;
    };
    g.restored_namespace_skip = Some(RestoredNamespaceSkip {
      manifest_stat,
      completed_executions: g.completed_executions,
    });
  }

  async fn consume_restored_snapshot_skip(self: &Arc<Self>) -> bool {
    let skip = lock(&self.guarded).restored_namespace_skip.take();
    let Some(skip) = skip else {
      return false;
    };
    if lock(&self.guarded).completed_executions != skip.completed_executions {
      return false;
    }
    let Some(manifest_path) = self
      .options
      .snapshot
      .as_ref()
      .map(|cfg| cfg.manifest_path.clone())
    else {
      return false;
    };
    let stat = tokio::task::spawn_blocking(move || manifest_stat_of(&manifest_path))
      .await
      .ok()
      .flatten();
    stat == skip.manifest_stat
  }

  pub(crate) fn schedule_snapshot(self: &Arc<Self>) {
    let Some(cfg) = &self.options.snapshot else {
      return;
    };
    let debounce = cfg.debounce_ms.unwrap_or(DEFAULT_SNAPSHOT_DEBOUNCE_MS);
    let mut timer = lock(&self.snapshot_timer);
    if let Some(existing) = timer.take() {
      existing.abort();
    }
    let inner = Arc::downgrade(self);
    *timer = Some(tokio::spawn(async move {
      tokio::time::sleep(Duration::from_millis(debounce)).await;
      if let Some(inner) = inner.upgrade() {
        if inner.consume_restored_snapshot_skip().await {
          return;
        }
        let (held, completed) = {
          let g = lock(&inner.guarded);
          (g.restore_boot_hold, g.completed_executions)
        };
        if held.is_some_and(|held| completed <= held + 1) {
          return;
        }
        inner
          .capture_snapshot(Some(SNAPSHOT_EXECUTION_TIMEOUT_MS), false)
          .await;
      }
    }));
  }

  pub(crate) async fn flush_snapshot_for_dispose(self: &Arc<Self>) {
    let slot = lock(&self.flush_memo)
      .get_or_insert_with(MemoSlot::new)
      .clone();
    let owns = {
      let memo = lock(&self.flush_memo);
      matches!(memo.as_ref(), Some(current) if Arc::ptr_eq(current, &slot))
    };
    if owns {
      self.run_snapshot_flush_for_dispose().await;
      slot.finish(None);
      slot.clear_if_current(&self.flush_memo);
    } else {
      let _ = slot.wait().await;
    }
  }

  async fn run_snapshot_flush_for_dispose(self: &Arc<Self>) {
    if self.options.snapshot.is_none() || !self.is_running_state() {
      return;
    }
    if lock(&self.guarded).pending_restore || lock(&self.guarded).restore_incomplete {
      return;
    }
    lock(&self.guarded).flushing_snapshot_for_dispose = true;
    async {
      if lock(&self.guarded).active_execution.is_some() {
        let _ = self.interrupt(None).await;
      }
      let timeout = Duration::from_millis(SNAPSHOT_EXECUTION_TIMEOUT_MS);
      if tokio::time::timeout(timeout, self.execution_queue.lock())
        .await
        .is_err()
      {
        return;
      }
      self
        .capture_snapshot(Some(SNAPSHOT_EXECUTION_TIMEOUT_MS), false)
        .await;
    }
    .await;
    lock(&self.guarded).flushing_snapshot_for_dispose = false;
  }
}

#[cfg(test)]
#[tokio::test(start_paused = true)]
async fn dispose_drains_on_release_or_at_the_snapshot_deadline() {
  use super::{KernelManagerOptions, ReplKernelManager};
  use crate::execution::kernel::shared::KernelSnapshotConfig;

  let manager = ReplKernelManager::new(KernelManagerOptions {
    snapshot: Some(KernelSnapshotConfig {
      path: "snapshot".into(),
      manifest_path: "manifest".into(),
      max_bytes: None,
      max_variable_bytes: None,
      debounce_ms: None,
    }),
    ..Default::default()
  });
  let inner = &manager.inner;
  let timeout = Duration::from_millis(SNAPSHOT_EXECUTION_TIMEOUT_MS);
  let tick = Duration::from_millis(1);
  for release in [true, false] {
    lock(&inner.guarded).state = KernelState::Running;
    let held = inner.execution_queue.lock().await;
    let flush = inner.flush_snapshot_for_dispose();
    tokio::pin!(flush);
    assert!(futures::poll!(&mut flush).is_pending());
    assert!(lock(&inner.guarded).flushing_snapshot_for_dispose);
    if release {
      tokio::time::advance(tick).await;
      lock(&inner.guarded).state = KernelState::Idle;
      drop(held);
    } else {
      tokio::time::advance(timeout.saturating_sub(tick)).await;
      assert!(futures::poll!(&mut flush).is_pending());
      tokio::time::advance(tick).await;
    }
    assert!(futures::poll!(&mut flush).is_ready());
    assert!(!lock(&inner.guarded).flushing_snapshot_for_dispose);
  }
}

struct ProbeClaimGuard<'a>(&'a std::sync::atomic::AtomicBool);

impl Drop for ProbeClaimGuard<'_> {
  fn drop(&mut self) {
    self.0.store(false, std::sync::atomic::Ordering::Release);
  }
}

async fn stats_after_commit(
  claim: &std::sync::atomic::AtomicBool,
  cfg: &crate::execution::kernel::shared::KernelSnapshotConfig,
) -> Option<(ManifestStat, ManifestStat)> {
  if claim.swap(true, std::sync::atomic::Ordering::AcqRel) {
    return None;
  }
  let payload = cfg.path.clone();
  let manifest = cfg.manifest_path.clone();
  let _guard = ProbeClaimGuard(claim);
  let probe =
    tokio::task::spawn_blocking(move || (manifest_stat_of(&payload), manifest_stat_of(&manifest)));
  tokio::time::timeout(STAT_TIMEOUT, probe)
    .await
    .ok()
    .and_then(Result::ok)
    .and_then(|(payload, manifest)| payload.zip(manifest))
}
fn manifest_stat_of(path: &std::path::Path) -> Option<ManifestStat> {
  std::fs::metadata(path).ok().map(|m| ManifestStat {
    mtime: m.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH),
    size: m.len(),
  })
}

pub(super) fn as_string_array(fields: &Value, key: &str) -> Vec<String> {
  fields
    .get(key)
    .and_then(Value::as_array)
    .map_or_default(|a| {
      a.iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
    })
}

fn as_reason_array(fields: &Value, key: &str) -> Vec<SnapshotSkip> {
  fields
    .get(key)
    .and_then(Value::as_array)
    .map_or_default(|a| {
      a.iter()
        .filter_map(|entry| {
          let obj = entry.as_object()?;
          Some(SnapshotSkip {
            name: obj.get("name")?.as_str()?.to_string(),
            reason: obj
              .get("reason")
              .and_then(Value::as_str)
              .unwrap_or_default()
              .to_string(),
          })
        })
        .collect()
    })
}
