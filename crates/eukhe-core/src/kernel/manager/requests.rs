//! Request plumbing: enqueue/execute state machine, signal enum, and failure
//! description helpers.

use super::{
  anyhow, lock, merge_signals, oneshot, AbortSignal, ActiveExecution, Arc, AsyncWriteExt, Duration,
  ExecBuffers, ExecuteOptions, ExecuteResult, ExecuteStatus, Instant, InternalExecuteResult,
  KernelStartOptions, Mutex, ReplKernelManager, Request, KERNEL_ABORT_GRACE_MS,
};

// ---------------------------------------------------------------------------
// Request plumbing
// ---------------------------------------------------------------------------

pub(crate) use crate::platform::process::Signal;

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Background {
  pub(super) text: String,
  pub(super) chars: usize,
  pub(super) dropped_bytes: usize,
  pub(super) dropped_newlines: usize,
}

impl Background {
  pub(super) fn append(&mut self, text: &str, max_chars: usize) {
    let remaining = max_chars.saturating_sub(self.chars);
    match text.char_indices().nth(remaining) {
      None => {
        self.text.push_str(text);
        self.chars += text.chars().count();
      }
      Some((end, _)) => {
        self.text.push_str(&text[..end]);
        self.chars = max_chars;
        let rest = &text[end..];
        self.dropped_bytes += rest.len();
        self.dropped_newlines += rest.matches('\n').count();
      }
    }
  }
}

pub(crate) fn describe_failure(result: &ExecuteResult) -> String {
  if let Some(error) = &result.error {
    if error.evalue.is_empty() {
      return error.ename.clone();
    }
    return format!("{}: {}", error.ename, error.evalue);
  }
  result.stderr.trim_end().to_string()
}

impl ReplKernelManager {
  /// Queue one protocol request (execute or state op) behind every other request.
  #[allow(clippy::too_many_lines)]
  pub(crate) async fn enqueue_request(
    &self,
    request: Request,
    opts: ExecuteOptions,
    execution_timeout_ms: Option<u64>,
  ) -> anyhow::Result<InternalExecuteResult> {
    let started = Instant::now();
    if !AbortSignal::is_active(opts.signal.as_ref()) {
      return Ok(InternalExecuteResult::aborted(started));
    }
    self
      .start(KernelStartOptions {
        signal: opts.signal.clone(),
        on_bootstrap_progress: None,
      })
      .await?;
    if self.is_defunct() {
      return Err(anyhow!("Kernel has been shut down"));
    }
    if lock(&self.inner.guarded).flushing_snapshot_for_dispose && !opts.internal {
      return Err(anyhow!("Kernel is shutting down"));
    }
    if !opts.protocol_repair {
      self
        .ensure_kernel_rebootstrapped(opts.signal.as_ref())
        .await?;
    }
    // Aborted while waiting on the re-bootstrap: settle now instead of
    // parking on the queue slot behind the still-running bootstrap.
    if !AbortSignal::is_active(opts.signal.as_ref()) {
      return Ok(InternalExecuteResult::aborted(started));
    }
    // Re-check: a final flush may have started while this request awaited
    // the lazy re-bootstrap; admitting it now would splice it between the
    // flush\'s captured queue and the final snapshot, unbounding the teardown.
    if lock(&self.inner.guarded).flushing_snapshot_for_dispose && !opts.internal {
      return Err(anyhow!("Kernel is shutting down"));
    }

    // A queued caller owns no cell yet: cancelling its admission must not
    // install an interrupt watcher against the current slot owner.
    let queue_guard = match opts.signal.as_ref() {
      None => self.inner.execution_queue.lock().await,
      Some(signal) => tokio::select! {
        biased;
        () = signal.cancelled() => return Ok(InternalExecuteResult::aborted(started)),
        guard = self.inner.execution_queue.lock() => guard,
      },
    };

    // A repair started while this request was queued:
    // release the slot so the repair\'s own restore can run, then requeue
    // behind it.
    if lock(&self.inner.guarded).protocol_repair.is_some() && !opts.protocol_repair {
      drop(queue_guard);
      self.wait_for_protocol_repair(opts.signal.as_ref()).await?;
      return Box::pin(self.enqueue_request(request, opts, execution_timeout_ms)).await;
    }

    if self.is_defunct() {
      return Err(anyhow!("Kernel has been shut down"));
    }

    // Bound the execution with an out-of-band abort (interrupt + grace).
    let timeout_signal = execution_timeout_ms.map(|ms| {
      let signal = AbortSignal::new();
      let timer_signal = signal.clone();
      tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(ms)).await;
        timer_signal.abort();
      });
      signal
    });
    let merged = merge_signals(opts.signal.as_ref(), timeout_signal.clone());
    let mut opts = opts;
    opts.signal = merged;
    let result = self.execute_inner(request, opts, started).await;
    if let Some(signal) = &timeout_signal {
      signal.abort();
    }
    result
  }

  #[allow(clippy::too_many_lines)]
  async fn execute_inner(
    &self,
    request: Request,
    opts: ExecuteOptions,
    started: Instant,
  ) -> anyhow::Result<InternalExecuteResult> {
    let request_id = uuid::Uuid::new_v4().to_string();

    if !AbortSignal::is_active(opts.signal.as_ref()) {
      return Ok(InternalExecuteResult::aborted(started));
    }
    if lock(&self.inner.guarded).active_execution.is_some() {
      return Err(anyhow!("Kernel already has an active execution"));
    }

    let (result_tx, result_rx) = oneshot::channel();
    let (code, invalidates_capture) = match &request {
      Request::Execute { code } => (
        Arc::<str>::from(super::host_requests::cap_cell_source(code)),
        true,
      ),
      Request::Restore { .. } => (Arc::default(), true),
      Request::Snapshot { .. }
      | Request::ListNames
      | Request::Interrupt
      | Request::HostReply { .. }
      | Request::McpStatus { .. }
      | Request::Call { .. }
      | Request::Shutdown => (Arc::default(), false),
    };
    let execution = Arc::new(ActiveExecution {
      request_id,
      code,
      started,
      invalidates_capture,
      buffers: Mutex::new(ExecBuffers::default()),
      result_tx: Mutex::new(Some(result_tx)),
      opts,
    });
    {
      let mut g = lock(&self.inner.guarded);
      g.active_execution = Some(Arc::clone(&execution));
    }

    // Abort watcher: interrupts the kernel out-of-band, then kills it
    // after the grace window if the runtime did not settle the cell.
    if let Some(signal) = execution.opts.signal.clone() {
      // Weak on both sides: a never-fired signal leaves this watcher
      // pending forever, and a strong manager would pin the kernel
      // past the last manager's drop (the reader-retention class).
      let inner = Arc::downgrade(&self.inner);
      let weak_exec = Arc::downgrade(&execution);
      tokio::spawn(async move {
        signal.cancelled().await;
        let Some(execution) = weak_exec.upgrade() else {
          return;
        };
        let Some(inner) = inner.upgrade() else {
          return;
        };
        // A blocked request write holds the stdin mutex. Do not let an
        // interrupt queued behind it postpone the kill forever.
        // Dropping the interrupt at this deadline cannot tear its
        // frame: the ~60-byte frame is one write on a non-blocking
        // pipe, all-or-nothing below PIPE_BUF.
        let deadline = tokio::time::Instant::now() + Duration::from_millis(KERNEL_ABORT_GRACE_MS);
        tokio::select! {
            _ = inner.interrupt(Some(&execution.request_id)) => {},
            () = tokio::time::sleep_until(deadline) => {}
        }
        tokio::time::sleep_until(deadline).await;
        inner.kill_after_abort_grace(&execution);
      });
    }

    if !execution.opts.internal {
      lock(&self.inner.guarded).last_cell_code = Some(Arc::clone(&execution.code));
    }

    let mut send_task = {
      let writer = lock(&self.inner.child).as_ref().map(|c| c.stdin.clone());
      let Some(stdin) = writer else {
        lock(&self.inner.guarded).clear_execution(&execution);
        return Err(anyhow!("Kernel stdin is not connected"));
      };
      let line = request.line(&execution.request_id);
      drop(request);
      tokio::spawn(async move {
        let line = line?;
        let mut guard = stdin.lock().await;
        let Some(stdin) = guard.as_mut() else {
          return Err(anyhow!("Kernel stdin is not connected"));
        };
        stdin.write_all(&line).await?;
        stdin.flush().await?;
        Ok(())
      })
    };

    let mut reply = std::pin::pin!(async move {
      result_rx
        .await
        .unwrap_or_else(|_| Err(anyhow!("Kernel has been shut down")))
    });
    tokio::select! {
        sent = &mut send_task => {
            if let Err(error) = write_result(sent) {
                lock(&self.inner.guarded).clear_execution(&execution);
                return Err(error);
            }
            reply.await
        }
        settled = &mut reply => {
            // Only a killed request can skip the write. The dead kernel
            // never reads the rest; free the blocked writer's stdin lock.
            if matches!(&settled, Ok(result) if result.result.status == ExecuteStatus::Killed) {
                send_task.abort();
                return settled;
            }
            // A failed write outranks even an already-settled live cell.
            write_result(send_task.await).and(settled)
        }
    }
  }
}

fn write_result(sent: Result<anyhow::Result<()>, tokio::task::JoinError>) -> anyhow::Result<()> {
  sent.unwrap_or_else(|error| Err(anyhow!("{error}")))
}

#[cfg(test)]
mod tests {

  use super::*;
  use crate::kernel::manager::{
    commit_lane_frame, Event, KernelState, LaneFrame, LaneReply, LaneWaiter, MemoSlot,
  };
  use tokio::io::{AsyncBufReadExt, AsyncReadExt};

  fn running_manager() -> ReplKernelManager {
    let manager = ReplKernelManager::new(crate::kernel::shared::KernelManagerOptions::default());
    lock(&manager.inner.guarded).state = KernelState::Running;
    let started = MemoSlot::new();
    started.finish(None);
    *lock(&manager.inner.start_memo) = Some(started);
    manager
  }

  #[tokio::test]
  async fn queued_abort_leaves_current_execution_untouched() {
    let manager = running_manager();
    let owner_signal = AbortSignal::new();
    let (result_tx, mut result_rx) = oneshot::channel();
    let owner = Arc::new(ActiveExecution {
      request_id: "owner".to_owned(),
      code: Arc::from("owner_effect()"),
      started: Instant::now(),
      invalidates_capture: true,
      buffers: Mutex::new(ExecBuffers::default()),
      result_tx: Mutex::new(Some(result_tx)),
      opts: ExecuteOptions {
        signal: Some(owner_signal.clone()),
        ..Default::default()
      },
    });
    lock(&manager.inner.guarded).active_execution = Some(Arc::clone(&owner));
    let slot = manager.inner.execution_queue.lock().await;
    let signal = AbortSignal::new();
    let mut queued = Box::pin(manager.enqueue_request(
      Request::Execute {
        code: "must_not_run()".to_owned(),
      },
      ExecuteOptions {
        signal: Some(signal.clone()),
        protocol_repair: true,
        ..Default::default()
      },
      None,
    ));
    assert!(futures::poll!(&mut queued).is_pending());
    signal.abort();
    let result = tokio::time::timeout(Duration::from_secs(1), queued)
      .await
      .expect("queued cancellation settles before owner releases slot")
      .expect("queued abort result");
    assert_eq!(result.result.status, ExecuteStatus::Aborted);
    assert!(!owner_signal.is_aborted());
    assert!(matches!(
      result_rx.try_recv(),
      Err(oneshot::error::TryRecvError::Empty)
    ));
    assert!(Arc::ptr_eq(
      lock(&manager.inner.guarded)
        .active_execution
        .as_ref()
        .expect("owner remains active"),
      &owner,
    ));
    assert!(manager.is_running());
    drop(slot);
  }

  #[tokio::test(start_paused = true)]
  async fn lane_deadline_includes_stdin_admission_and_removes_waiter() {
    let manager = running_manager();
    let (writer, mut reader) = tokio::io::duplex(64);
    let stdin = tokio::sync::Mutex::new(Some(writer));
    let held = stdin.lock().await;
    let (waiter, rx) = LaneWaiter::enroll(&manager.inner);
    let deadline = tokio::time::sleep(Duration::from_millis(50));
    let mut request = Box::pin(waiter.settle(
      deadline,
      manager.inner.write_frame(&stdin, || Ok(b"effect\n")),
      rx,
    ));
    assert!(futures::poll!(&mut request).is_pending());
    tokio::time::advance(Duration::from_millis(50)).await;
    assert!(matches!(request.await, LaneReply::TimedOut));
    assert!(lock(&manager.inner.guarded).lane_waiters.is_empty());
    assert!(
      manager.is_running(),
      "waiting for admission cannot damage the owner"
    );
    drop(held);
    manager
      .inner
      .write_frame(&stdin, || Ok(b"next\n"))
      .await
      .expect("pipe remains usable");
    let mut bytes = [0; 5];
    reader
      .read_exact(&mut bytes)
      .await
      .expect("only admitted frame");
    assert_eq!(&bytes, b"next\n");
  }

  #[tokio::test(start_paused = true)]
  async fn lane_reply_uses_the_remaining_absolute_deadline() {
    let manager = running_manager();
    let (writer, mut reader) = tokio::io::duplex(64);
    let stdin = tokio::sync::Mutex::new(Some(writer));
    let held = stdin.lock().await;
    let (waiter, rx) = LaneWaiter::enroll(&manager.inner);
    let deadline = tokio::time::sleep(Duration::from_millis(50));
    let mut request = Box::pin(waiter.settle(
      deadline,
      manager.inner.write_frame(&stdin, || Ok(b"effect\n")),
      rx,
    ));
    assert!(futures::poll!(&mut request).is_pending());
    tokio::time::advance(Duration::from_millis(40)).await;
    drop(held);
    assert!(futures::poll!(&mut request).is_pending());
    let mut bytes = [0; 7];
    reader
      .read_exact(&mut bytes)
      .await
      .expect("one complete effect frame");
    assert_eq!(&bytes, b"effect\n");
    tokio::time::advance(Duration::from_millis(10)).await;
    assert!(matches!(request.await, LaneReply::TimedOut));
    assert!(lock(&manager.inner.guarded).lane_waiters.is_empty());
    assert!(
      manager.is_running(),
      "a committed frame is not a damaged transport"
    );
  }

  #[tokio::test]
  async fn dropped_lane_withdraws_stdin_admission_without_writing() {
    let manager = running_manager();
    let (writer, mut reader) = tokio::io::duplex(64);
    let stdin = tokio::sync::Mutex::new(Some(writer));
    let held = stdin.lock().await;
    let (waiter, rx) = LaneWaiter::enroll(&manager.inner);
    let mut request = Box::pin(waiter.settle(
      tokio::time::sleep(Duration::from_secs(1)),
      manager.inner.write_frame(&stdin, || Ok(b"cancelled\n")),
      rx,
    ));
    assert!(futures::poll!(&mut request).is_pending());
    drop(request);
    assert!(lock(&manager.inner.guarded).lane_waiters.is_empty());
    assert!(manager.is_running());
    drop(held);
    manager
      .inner
      .write_frame(&stdin, || Ok(b"next\n"))
      .await
      .expect("next write");
    let mut bytes = [0; 5];
    reader
      .read_exact(&mut bytes)
      .await
      .expect("only next frame");
    assert_eq!(&bytes, b"next\n");
  }

  #[tokio::test]
  async fn dropped_lane_after_commit_preserves_one_frame_without_replay() {
    let manager = running_manager();
    let (writer, mut reader) = tokio::io::duplex(64);
    let stdin = tokio::sync::Mutex::new(Some(writer));
    let (waiter, rx) = LaneWaiter::enroll(&manager.inner);
    let mut request = Box::pin(waiter.settle(
      tokio::time::sleep(Duration::from_secs(1)),
      manager.inner.write_frame(&stdin, || Ok(b"effect\n")),
      rx,
    ));
    assert!(futures::poll!(&mut request).is_pending());
    drop(request);
    assert!(lock(&manager.inner.guarded).lane_waiters.is_empty());
    assert!(manager.is_running());
    manager
      .inner
      .write_frame(&stdin, || Ok(b"next\n"))
      .await
      .expect("next write");
    stdin.lock().await.take();
    let mut bytes = Vec::new();
    reader
      .read_to_end(&mut bytes)
      .await
      .expect("complete committed frames");
    assert_eq!(bytes, b"effect\nnext\n");
  }

  #[tokio::test(start_paused = true)]
  async fn partial_frame_deadline_closes_transport_before_another_request() {
    let manager = running_manager();
    let (writer, mut reader) = tokio::io::duplex(1);
    let stdin = tokio::sync::Mutex::new(Some(writer));
    let (waiter, rx) = LaneWaiter::enroll(&manager.inner);
    let mut request = Box::pin(waiter.settle(
      tokio::time::sleep(Duration::from_millis(50)),
      manager.inner.write_frame(&stdin, || Ok(b"effect\n")),
      rx,
    ));
    assert!(futures::poll!(&mut request).is_pending());
    tokio::time::advance(Duration::from_millis(50)).await;
    assert!(matches!(request.await, LaneReply::TimedOut));
    assert!(manager.is_defunct());
    assert!(lock(&manager.inner.guarded).lane_waiters.is_empty());
    assert!(manager
      .inner
      .write_frame(&stdin, || Ok(b"next\n"))
      .await
      .is_err());
    let mut bytes = Vec::new();
    reader
      .read_to_end(&mut bytes)
      .await
      .expect("closed partial stream");
    assert_eq!(bytes, b"e");
  }

  #[tokio::test]
  async fn dropped_partial_frame_closes_transport_before_another_request() {
    let manager = running_manager();
    let (writer, mut reader) = tokio::io::duplex(1);
    let stdin = tokio::sync::Mutex::new(Some(writer));
    let (waiter, rx) = LaneWaiter::enroll(&manager.inner);
    let mut request = Box::pin(waiter.settle(
      tokio::time::sleep(Duration::from_secs(1)),
      manager.inner.write_frame(&stdin, || Ok(b"effect\n")),
      rx,
    ));
    assert!(futures::poll!(&mut request).is_pending());
    drop(request);
    assert!(manager.is_defunct());
    assert!(lock(&manager.inner.guarded).lane_waiters.is_empty());
    assert!(manager
      .inner
      .write_frame(&stdin, || Ok(b"next\n"))
      .await
      .is_err());
    let mut bytes = Vec::new();
    reader
      .read_to_end(&mut bytes)
      .await
      .expect("closed partial stream");
    assert_eq!(bytes, b"e");
  }

  #[tokio::test(start_paused = true)]
  async fn expired_lane_deadline_never_admits_a_frame() {
    let manager = running_manager();
    let (writer, mut reader) = tokio::io::duplex(64);
    let stdin = tokio::sync::Mutex::new(Some(writer));
    let (waiter, rx) = LaneWaiter::enroll(&manager.inner);
    let deadline = tokio::time::sleep(Duration::from_millis(50));
    tokio::time::advance(Duration::from_millis(50)).await;
    let reply = waiter
      .settle(
        deadline,
        manager.inner.write_frame(&stdin, || Ok(b"expired\n")),
        rx,
      )
      .await;
    assert!(matches!(reply, LaneReply::TimedOut));
    assert!(lock(&manager.inner.guarded).lane_waiters.is_empty());
    assert!(manager.is_running());
    manager
      .inner
      .write_frame(&stdin, || Ok(b"next\n"))
      .await
      .expect("next write");
    stdin.lock().await.take();
    let mut bytes = Vec::new();
    reader
      .read_to_end(&mut bytes)
      .await
      .expect("only admitted frame");
    assert_eq!(bytes, b"next\n");
  }

  #[tokio::test]
  async fn frame_io_error_preserves_cause_and_invalidates_transport() {
    let manager = running_manager();
    let (writer, reader) = tokio::io::duplex(1);
    let stdin = tokio::sync::Mutex::new(Some(writer));
    drop(reader);
    let error = manager
      .inner
      .write_frame(&stdin, || Ok(b"effect\n"))
      .await
      .expect_err("closed reader fails write");
    assert_eq!(
      error
        .downcast_ref::<std::io::Error>()
        .expect("original IO error")
        .kind(),
      std::io::ErrorKind::BrokenPipe,
    );
    assert!(manager.is_defunct());
    assert!(stdin.lock().await.is_none());
  }

  #[tokio::test]
  async fn failed_frame_write_outranks_an_already_received_reply() {
    let manager = running_manager();
    let (waiter, rx) = LaneWaiter::enroll(&manager.inner);
    let tx = lock(&manager.inner.guarded)
      .lane_waiters
      .remove(&waiter.id)
      .expect("registration");
    tx.send(serde_json::json!({"status": "ok"}))
      .expect("early reply");
    let reply = waiter
      .settle(
        tokio::time::sleep(Duration::from_secs(1)),
        async { Err(anyhow!("original write failure")) },
        rx,
      )
      .await;
    match reply {
      LaneReply::Unreachable(error) => assert_eq!(error.to_string(), "original write failure"),
      LaneReply::Success(_) | LaneReply::Failed(_) | LaneReply::Stopped | LaneReply::TimedOut => {
        panic!("write failure must outrank an early reply")
      }
    }
    assert!(lock(&manager.inner.guarded).lane_waiters.is_empty());
  }

  #[tokio::test(start_paused = true)]
  async fn lane_wire_budget_excludes_stdin_admission_delay() {
    let manager = running_manager();
    let (writer, reader) = tokio::io::duplex(256);
    let mut reader = tokio::io::BufReader::new(reader);
    let stdin = tokio::sync::Mutex::new(Some(writer));
    let held = stdin.lock().await;
    let started = tokio::time::Instant::now();
    let (waiter, rx) = LaneWaiter::enroll(&manager.inner);
    let id = waiter.id.clone();
    let mut request = Box::pin(waiter.settle(
      tokio::time::sleep(Duration::from_secs(1)),
      manager.inner.write_frame(&stdin, || {
        LaneFrame::new(serde_json::json!({"type": "call", "timeout_ms": 70}))
          .after_admission(started.elapsed())
      }),
      rx,
    ));
    assert!(futures::poll!(&mut request).is_pending());
    tokio::time::advance(Duration::from_millis(40)).await;
    drop(held);
    assert!(futures::poll!(&mut request).is_pending());
    let mut bytes = Vec::new();
    reader
      .read_until(b'\n', &mut bytes)
      .await
      .expect("admitted frame");
    let frame: serde_json::Value = serde_json::from_slice(&bytes).expect("frame JSON");
    assert_eq!(
      frame,
      serde_json::json!({"type": "call", "timeout_ms": 30.0})
    );
    manager
      .inner
      .handle_event(Event::Done {
        id,
        fields: serde_json::json!({"status": "ok"}),
      })
      .await;
    assert!(matches!(request.await, LaneReply::Success(_)));
    assert!(lock(&manager.inner.guarded).lane_waiters.is_empty());
    assert!(manager.is_running());
  }

  #[tokio::test(start_paused = true)]
  async fn exhausted_wire_budget_never_writes_or_damages_transport() {
    let manager = running_manager();
    let (writer, mut reader) = tokio::io::duplex(256);
    let stdin = tokio::sync::Mutex::new(Some(writer));
    let held = stdin.lock().await;
    let started = tokio::time::Instant::now();
    let (waiter, rx) = LaneWaiter::enroll(&manager.inner);
    let mut request = Box::pin(waiter.settle(
      tokio::time::sleep(Duration::from_secs(1)),
      manager.inner.write_frame(&stdin, || {
        LaneFrame::new(serde_json::json!({"type": "call", "timeout_ms": 40}))
          .after_admission(started.elapsed())
      }),
      rx,
    ));
    assert!(futures::poll!(&mut request).is_pending());
    tokio::time::advance(Duration::from_millis(50)).await;
    drop(held);
    assert!(matches!(request.await, LaneReply::TimedOut));
    assert!(lock(&manager.inner.guarded).lane_waiters.is_empty());
    assert!(manager.is_running());
    manager
      .inner
      .write_frame(&stdin, || Ok(b"next\n"))
      .await
      .expect("next write");
    stdin.lock().await.take();
    let mut bytes = Vec::new();
    reader
      .read_to_end(&mut bytes)
      .await
      .expect("only admitted frame");
    assert_eq!(bytes, b"next\n");
  }

  #[tokio::test(start_paused = true)]
  async fn partial_frame_cannot_use_reply_margin_to_outlive_user_deadline() {
    let manager = running_manager();
    let (writer, mut reader) = tokio::io::duplex(1);
    let stdin = tokio::sync::Mutex::new(Some(writer));
    let started = tokio::time::Instant::now();
    let frame = LaneFrame::new(serde_json::json!({"type": "call", "timeout_ms": 20}));
    let (waiter, rx) = LaneWaiter::enroll(&manager.inner);
    let write = commit_lane_frame(
      Some(tokio::time::sleep(frame.timeout.expect("positive timeout"))),
      manager
        .inner
        .write_frame(&stdin, || frame.after_admission(started.elapsed())),
    );
    let mut request =
      Box::pin(waiter.settle(tokio::time::sleep(Duration::from_secs(1)), write, rx));
    assert!(futures::poll!(&mut request).is_pending());
    tokio::time::advance(Duration::from_millis(20)).await;
    assert!(matches!(
      futures::poll!(&mut request),
      std::task::Poll::Ready(LaneReply::TimedOut)
    ));
    drop(request);
    assert!(manager.is_defunct());
    assert!(lock(&manager.inner.guarded).lane_waiters.is_empty());
    assert!(manager
      .inner
      .write_frame(&stdin, || Ok(b"next\n"))
      .await
      .is_err());
    let mut bytes = Vec::new();
    reader
      .read_to_end(&mut bytes)
      .await
      .expect("closed partial stream");
    assert_eq!(bytes, b"{");
  }

  #[cfg(unix)]
  #[tokio::test]
  async fn bounded_execute_settles_when_kernel_stops_reading_stdin() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::TempDir::new().expect("temp dir");
    let python = dir.path().join("ready-but-not-reading");
    std::fs::write(
            &python,
            "#!/usr/bin/env python3\nimport json, time\nprint(json.dumps({'event': 'ready', 'protocol': 3, 'python': '3.13.0'}), flush=True)\ntime.sleep(30)\n",
        )
        .expect("write fake kernel");
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755))
      .expect("chmod fake kernel");
    let manager = ReplKernelManager::new(crate::kernel::shared::KernelManagerOptions {
      python: Some(python),
      ..Default::default()
    });
    manager
      .start(KernelStartOptions::default())
      .await
      .expect("ready handshake");
    // Larger than the stdin pipe: the request writer holds its mutex while
    // waiting for this non-reader, so the interrupt write cannot acquire it.
    let code = "x".repeat(1024 * 1024);
    let result = tokio::time::timeout(
      Duration::from_secs(4),
      manager.execute_bounded(&code, ExecuteOptions::default(), Some(100)),
    )
    .await;
    let result = result
      .expect("timeout must settle even when the interrupt cannot write")
      .expect("bounded execute returns a result");
    assert_eq!(result.status, ExecuteStatus::Killed);
    assert!(
      manager.is_defunct(),
      "the unanswered abort kills the kernel"
    );
    manager.kill();
  }

  #[test]
  fn capped_append_keeps_whole_characters_and_counts_the_dropped_rest() {
    let frames = ["", "a", "é", "🍁", "x\ny", "é🍁a\nbc", "", "tail"];
    let all: String = frames.concat();
    for cap in [0, 1, 2, 3, 4, 7, 65_536] {
      let mut actual = Background::default();
      for text in frames {
        actual.append(text, cap);
      }
      let kept: String = all.chars().take(cap).collect();
      let rest = &all[kept.len()..];
      assert_eq!(
        actual,
        Background {
          text: kept.clone(),
          chars: kept.chars().count(),
          dropped_bytes: rest.len(),
          dropped_newlines: rest.matches('\n').count(),
        }
      );
    }
  }
}
