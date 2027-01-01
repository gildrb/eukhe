use super::{
  anyhow, lock, merge_signals, oneshot, AbortSignal, ActiveExecution, Arc, AsyncWriteExt, Duration,
  ExecBuffers, ExecuteOptions, ExecuteResult, ExecuteStatus, Instant, InternalExecuteResult,
  KernelStartOptions, Mutex, ReplKernelManager, Request, KERNEL_ABORT_GRACE_MS,
};

pub(crate) use eukhe_platform::subprocess::Signal;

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
    if !AbortSignal::is_active(opts.signal.as_ref()) {
      return Ok(InternalExecuteResult::aborted(started));
    }
    if lock(&self.inner.guarded).flushing_snapshot_for_dispose && !opts.internal {
      return Err(anyhow!("Kernel is shutting down"));
    }

    // A queued caller owns no cell yet: cancelling its admission must not
    // install an interrupt watcher against the current slot owner.
    let queue_guard = if let Some(signal) = opts.signal.as_ref() {
      tokio::select! {
        biased;
        () = signal.cancelled() => return Ok(InternalExecuteResult::aborted(started)),
        guard = self.inner.execution_queue.lock() => guard,
      }
    } else {
      self.inner.execution_queue.lock().await
    };

    if lock(&self.inner.guarded).protocol_repair.is_some() && !opts.protocol_repair {
      drop(queue_guard);
      self.wait_for_protocol_repair(opts.signal.as_ref()).await?;
      return Box::pin(self.enqueue_request(request, opts, execution_timeout_ms)).await;
    }

    if self.is_defunct() {
      return Err(anyhow!("Kernel has been shut down"));
    }

    let timeout = execution_timeout_ms.map(Duration::from_millis);
    let timeout_signal = timeout.map(|_| AbortSignal::new());
    let mut opts = opts;
    opts.signal = merge_signals(opts.signal.as_ref(), timeout_signal.clone());
    let result = self.execute_inner(request, opts, started, timeout).await;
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
    timeout: Option<Duration>,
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
    let mut buffers = ExecBuffers::default();
    let watcher = opts.signal.as_ref().map(|signal| {
      let (tx, rx) = oneshot::channel();
      buffers.watcher_done = Some(tx);
      (signal.clone(), rx)
    });
    let execution = Arc::new(ActiveExecution {
      request_id,
      code,
      started,
      invalidates_capture,
      buffers: Mutex::new(buffers),
      result_tx: Mutex::new(Some(result_tx)),
      opts,
    });
    {
      let mut g = lock(&self.inner.guarded);
      g.active_execution = Some(Arc::clone(&execution));
    }

    if let Some((signal, mut finished)) = watcher {
      let inner = Arc::downgrade(&self.inner);
      let weak_exec = Arc::downgrade(&execution);
      tokio::spawn(async move {
        tokio::select! {
          biased;
          _ = &mut finished => return,
          () = wait_for_abort(&signal, timeout) => {},
        }
        let Some(execution) = weak_exec.upgrade() else {
          return;
        };
        let Some(inner) = inner.upgrade() else {
          return;
        };
        let deadline = tokio::time::Instant::now() + Duration::from_millis(KERNEL_ABORT_GRACE_MS);
        tokio::select! {
            _ = inner.interrupt(Some(&execution.request_id)) => {},
            () = tokio::time::sleep_until(deadline) => {}
        }
        tokio::select! {
          _ = finished => {},
          () = tokio::time::sleep_until(deadline) => inner.kill_after_abort_grace(&execution),
        }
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
            if matches!(&settled, Ok(result) if result.result.status == ExecuteStatus::Killed) {
                send_task.abort();
                return settled;
            }
            write_result(send_task.await).and(settled)
        }
    }
  }
}

async fn wait_for_abort(signal: &AbortSignal, timeout: Option<Duration>) {
  if let Some(limit) = timeout {
    if tokio::time::timeout(limit, signal.cancelled())
      .await
      .is_err()
    {
      signal.abort();
    }
  } else {
    signal.cancelled().await;
  }
}

fn write_result(sent: Result<anyhow::Result<()>, tokio::task::JoinError>) -> anyhow::Result<()> {
  sent.unwrap_or_else(|error| Err(anyhow!("{error}")))
}

#[cfg(test)]
#[tokio::test(start_paused = true)]
async fn cleared_execution_releases_its_watcher_without_cancelling_the_caller() {
  let runtime = tokio::runtime::Handle::current().metrics();
  let before = runtime.num_alive_tasks();
  let manager = ReplKernelManager::new(super::KernelManagerOptions::default());
  let caller = AbortSignal::new();
  let result = manager
    .execute_inner(
      Request::ListNames,
      ExecuteOptions {
        signal: Some(caller.clone()),
        ..Default::default()
      },
      Instant::now(),
      None,
    )
    .await;
  assert!(result.is_err());
  tokio::task::yield_now().await;
  assert_eq!(runtime.num_alive_tasks(), before);
  assert!(!caller.is_aborted());
}

#[cfg(test)]
#[path = "requests_tests.rs"]
mod tests;
