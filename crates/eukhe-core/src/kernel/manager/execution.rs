//! Execution bookkeeping: request writes, interrupts, the kill after an
//! unanswered abort, and
//! active-execution resolution plus late-sent agent message handlers.

use super::{
  anyhow, json, lock, parse_sent_agent_message, AbortSignal, ActiveExecution, Arc, AsyncWriteExt,
  Background, BackgroundOutput, ExecBuffers, ExecuteResult, ExecuteStatus, Guarded, Inner,
  InternalExecuteResult, LateSentAgentMessageCallback, Value, AGENT_MESSAGE_DISPLAY_MIME,
  MAX_LATE_SENT_AGENT_MESSAGE_HANDLERS,
};

/// An absent pipe slot is an in-progress frame, never a reusable stream.
/// Only a complete write returns the pipe to its slot.
struct IncompleteFrame<'a, W> {
  inner: &'a Inner,
  slot: &'a mut Option<W>,
  generation: u64,
}

impl<W> Drop for IncompleteFrame<'_, W> {
  fn drop(&mut self) {
    if self.slot.is_none() && lock(&self.inner.guarded).start_generation == self.generation {
      self
        .inner
        .append_diagnostic("incomplete kernel request frame; terminating transport");
      self.inner.kill();
    }
  }
}

impl ActiveExecution {
  fn send_result(&self, result: anyhow::Result<InternalExecuteResult>) {
    if let Some(tx) = lock(&self.result_tx).take() {
      let _ = tx.send(result);
    }
  }
}

impl Inner {
  /// Write one JSON-lines request frame; completes when the OS accepted the bytes.
  pub(crate) async fn write_line(&self, frame: &Value) -> anyhow::Result<()> {
    let mut line = frame.to_string();
    line.push('\n');
    self.write_line_with(|| Ok(line)).await
  }

  /// Prepare deadline-sensitive frames only after stdin admission.
  pub(super) async fn write_line_with(
    &self,
    line: impl FnOnce() -> anyhow::Result<String>,
  ) -> anyhow::Result<()> {
    let stdin = {
      let child = lock(&self.child);
      child
        .as_ref()
        .map(|c| c.stdin.clone())
        .ok_or_else(|| anyhow!("Kernel stdin is not connected"))?
    };
    self.write_frame(&stdin, line).await
  }

  /// Mutex admission is cancellation-safe. Once writing starts, cancellation
  /// or an IO error closes the pipe and ends this kernel, never splicing a
  /// later request into an incomplete JSON frame.
  pub(super) async fn write_frame<W: tokio::io::AsyncWrite + Unpin, L: AsRef<[u8]>>(
    &self,
    stdin: &tokio::sync::Mutex<Option<W>>,
    line: impl FnOnce() -> anyhow::Result<L>,
  ) -> anyhow::Result<()> {
    let generation = lock(&self.guarded).start_generation;
    let mut guard = stdin.lock().await;
    let line = line()?;
    let Some(mut writer) = guard.take() else {
      return Err(anyhow!("Kernel stdin is not connected"));
    };
    let pending = IncompleteFrame {
      inner: self,
      slot: &mut guard,
      generation,
    };
    writer.write_all(line.as_ref()).await?;
    writer.flush().await?;
    *pending.slot = Some(writer);
    Ok(())
  }

  pub(crate) async fn interrupt(&self, id: Option<&str>) -> anyhow::Result<()> {
    let mut frame = json!({ "type": "interrupt" });
    if let Some(id) = id {
      frame["id"] = json!(id);
    }
    self.write_line(&frame).await
  }

  /// The abort's interrupt went unanswered past the grace: settle the
  /// request as killed with the output so far, then kill the kernel's
  /// process group. The manager turns defunct; the next start revives the
  /// last namespace snapshot.
  pub(crate) fn kill_after_abort_grace(&self, execution: &Arc<ActiveExecution>) {
    let Some((mut buffers, background)) = self.settle(execution) else {
      return;
    };
    buffers.status = ExecuteStatus::Killed;
    execution.send_output(buffers, background);
    self.kill();
  }

  pub(crate) fn reject_active_execution(&self, message: &str) {
    let mut g = lock(&self.guarded);
    let Some(execution) = g.active_execution.take() else {
      return;
    };
    g.background = Background::default();
    drop(g);
    execution.send_result(Err(anyhow!("{message}")));
  }

  pub(crate) fn finish_active_execution(&self, execution: &Arc<ActiveExecution>) {
    if let Some((mut buffers, background)) = self.settle(execution) {
      if !AbortSignal::is_active(execution.opts.signal.as_ref()) {
        buffers.status = ExecuteStatus::Aborted;
      }
      execution.send_output(buffers, background);
    }
  }

  /// Publish the late handler and claim both outputs before another event can route.
  fn settle(&self, execution: &Arc<ActiveExecution>) -> Option<(ExecBuffers, Background)> {
    let mut slot = lock(&execution.buffers);
    let mut g = lock(&self.guarded);
    let background = g.clear_execution(execution)?;
    let buffers = std::mem::replace(
      &mut *slot,
      ExecBuffers {
        settled: true,
        ..ExecBuffers::default()
      },
    );
    g.completed_executions += 1;
    if !execution.opts.internal {
      g.user_executions += 1;
    }
    // The freshness memo describes the namespace as of its
    // commit. A settled request that runs user-namespace code
    // (an execute — the bootstrap class included, internal or
    // not) or replaces the namespace wholesale (a restore) ends
    // that description: the next capture must re-dump. The
    // state reads (the listing) and the captures themselves do
    // not clear it — the captures re-arm the memo at their own
    // commits.
    if execution.invalidates_capture {
      g.invalidate_capture();
    }
    if let Some(callback) = execution.opts.on_late_sent_agent_message.clone() {
      g.register_late_sent_agent_message_handler(&execution.request_id, callback);
    }
    Some((buffers, background))
  }
}

impl ActiveExecution {
  fn send_output(&self, buffers: ExecBuffers, background: Background) {
    let result = ExecuteResult {
      stdout: buffers.stdout,
      stderr: buffers.stderr,
      result: buffers.result,
      attachments: (!buffers.attachments.is_empty()).then_some(buffers.attachments),
      sent_agent_messages: (!buffers.sent_agent_messages.is_empty())
        .then_some(buffers.sent_agent_messages),
      bash_commands: buffers.bash_commands,
      background_output: (!background.text.is_empty() || background.dropped_bytes > 0).then_some(
        BackgroundOutput {
          text: background.text,
          dropped_bytes: background.dropped_bytes,
          dropped_newlines: background.dropped_newlines,
        },
      ),
      status: buffers.status,
      error: buffers.error,
      duration_ms: self.started.elapsed().as_millis() as u64,
    };
    self.send_result(Ok(InternalExecuteResult {
      result,
      done_fields: buffers.done_fields,
    }));
  }
}

impl Guarded {
  /// A stale writer or timer cannot consume a newer request's output.
  pub(super) fn clear_execution(&mut self, execution: &Arc<ActiveExecution>) -> Option<Background> {
    self
      .active_execution
      .take_if(|active| Arc::ptr_eq(active, execution))?;
    Some(std::mem::take(&mut self.background))
  }

  fn register_late_sent_agent_message_handler(
    &mut self,
    request_id: &str,
    callback: LateSentAgentMessageCallback,
  ) {
    self
      .late_handlers
      .retain(|(existing, _)| existing != request_id);
    self
      .late_handlers
      .push_back((request_id.to_string(), callback));
    while self.late_handlers.len() > MAX_LATE_SENT_AGENT_MESSAGE_HANDLERS {
      self.late_handlers.pop_front();
    }
  }
}

impl Inner {
  pub(crate) fn dispatch_late_sent_agent_message(
    &self,
    request_id: Option<&str>,
    data: &Value,
  ) -> bool {
    let Some(request_id) = request_id else {
      return false;
    };
    let Some(message) = data
      .get(AGENT_MESSAGE_DISPLAY_MIME)
      .and_then(parse_sent_agent_message)
    else {
      return false;
    };
    let callback = {
      let mut g = lock(&self.guarded);
      let Some(position) = g.late_handlers.iter().position(|(id, _)| id == request_id) else {
        return false;
      };
      let entry = g.late_handlers.remove(position).expect("position checked");
      let callback = entry.1.clone();
      // Refresh recency, matching the TS map delete+set.
      g.late_handlers.push_back(entry);
      callback
    };
    callback(message);
    true
  }
}
