//! Event dispatch: kernel protocol events routed to streams, display updates,
//! and background output buffers.

use super::{
  lock, parse_attachment_display, parse_sent_agent_message, ActiveExecution, Arc, Event,
  ExecuteStatus, Guarded, Inner, KernelBashCommands, KernelError, OutputSink, StreamName, Value,
  AGENT_MESSAGE_DISPLAY_MIME, ATTACHMENT_DISPLAY_MIME, BASH_ACTIVITY_DISPLAY_MIME,
  BASH_COMMAND_DISPLAY_MIME, MAX_ATTACHMENT_DATA_CHARS, MAX_BACKGROUND_OUTPUT_CHARS,
};

pub(super) enum PreparedEvent {
  Event(Event),
  HostRequest(super::host_requests::PreparedHostRequestTask),
}

// ---------------------------------------------------------------------------
// Event dispatch
// ---------------------------------------------------------------------------

impl Inner {
  /// Only registration runs early. The owned future remains unpolled until
  /// this action reaches its original place in the protocol stream.
  pub(super) fn prepare_event(
    self: &Arc<Self>,
    event: Event,
    attribution: super::host_requests::HostAttribution,
  ) -> PreparedEvent {
    match event {
      Event::HostRequest { id, data, origin }
        if data.get("type").and_then(Value::as_str) == Some("jobs.wait") =>
      {
        PreparedEvent::HostRequest(self.prepare_host_request_task(id, data, origin, attribution))
      }
      event => PreparedEvent::Event(event),
    }
  }

  pub(super) async fn handle_prepared_event(self: &Arc<Self>, event: PreparedEvent) {
    match event {
      PreparedEvent::Event(event) => self.handle_event(event).await,
      PreparedEvent::HostRequest(task) => self.start_prepared_host_request(task),
    }
  }

  fn execution_for(&self, id: Option<&str>) -> Option<Arc<ActiveExecution>> {
    lock(&self.guarded).execution_for(id)
  }

  pub(crate) async fn handle_event(self: &Arc<Self>, event: Event) {
    match event {
      Event::Display { id, ref data } => {
        if let Some(activity) = data.get(BASH_ACTIVITY_DISPLAY_MIME) {
          let Some(obj) = activity.as_object() else {
            return;
          };
          let activity_id = obj.get("id").and_then(Value::as_str).unwrap_or_default();
          let pid = obj.get("pid").and_then(Value::as_i64).unwrap_or_default();
          let active = obj.get("active").and_then(Value::as_bool);
          if activity_id.len() == 32
            && activity_id.chars().all(|c| c.is_ascii_hexdigit())
            && pid > 0
            && matches!(active, Some(true | false))
          {
            let mut settled = false;
            {
              let mut g = lock(&self.guarded);
              if active == Some(true) {
                g.background_bash_handles
                  .entry(activity_id.to_string())
                  .or_insert(pid as i32);
              } else if g.background_bash_handles.get(activity_id) == Some(&(pid as i32)) {
                g.background_bash_handles.remove(activity_id);
                // The last live handle settled: the completion
                // notice for it is already admitted, so owed
                // continuations may resume. The settlement is
                // recorded on the map before the callback runs.
                settled = g.background_bash_handles.is_empty();
              }
            }
            if settled {
              self.notify_background_work_settled();
            }
          }
          return;
        }
        self.dispatch_display(id.as_deref(), data).await;
      }
      Event::Ready { protocol } => {
        if let Some(tx) = lock(&self.guarded).ready_tx.take() {
          let _ = tx.send(Ok(protocol));
        }
      }
      Event::HostRequest { id, data, origin } => self.start_host_request(id, data, origin),
      Event::Stdout { id, text } => {
        self
          .route_stream(id.as_deref(), StreamName::Stdout, text)
          .await;
      }
      Event::Stderr { id, text } => {
        self
          .route_stream(id.as_deref(), StreamName::Stderr, text)
          .await;
      }
      Event::Result { id, text } => {
        // A long value arrives in several frames, in order.
        if let Some(execution) = self.execution_for(Some(&id)) {
          lock(&execution.buffers)
            .result
            .get_or_insert_with(String::new)
            .push_str(&text);
        }
      }
      Event::Error {
        id,
        ename,
        evalue,
        traceback,
      } => {
        if let Some(execution) = self.execution_for(id.as_deref()) {
          let mut buffers = lock(&execution.buffers);
          buffers.error = Some(KernelError {
            ename,
            evalue,
            traceback,
          });
          buffers.status = ExecuteStatus::Error;
        } else if id.is_none() {
          // A protocol-level error without a cell id is runtime noise.
          self.append_diagnostic(&format!("protocol error: {evalue}"));
        }
      }
      Event::Done { id, fields } => {
        if let Some(waiter) = lock(&self.guarded).lane_waiters.remove(&id) {
          let _ = waiter.send(fields);
          return;
        }
        if let Some(execution) = self.execution_for(Some(&id)) {
          {
            let mut buffers = lock(&execution.buffers);
            if !super::reply_succeeded(&fields) && buffers.status == ExecuteStatus::Ok {
              buffers.status = ExecuteStatus::Error;
              // State requests report failures as a done reason
              // without an error event.
              buffers.error =
                fields
                  .get("reason")
                  .and_then(Value::as_str)
                  .map(|reason| KernelError {
                    ename: "KernelError".to_string(),
                    evalue: reason.to_string(),
                    traceback: Vec::new(),
                  });
            }
            buffers.done_fields = Some(fields);
          }
          self.finish_active_execution(&execution);
          return;
        }
        // A done outside the active execution settles its waiter.
        let waiter = lock(&self.guarded).pending_done_waiters.remove(&id);
        if let Some(tx) = waiter {
          let _ = tx.send(());
        }
      }
    }
  }

  /// stdout/stderr events: attributed to the active execution when the id
  /// matches, otherwise buffered as background output.
  async fn route_stream(&self, id: Option<&str>, stream: StreamName, text: String) {
    self
      .stream_bytes
      .fetch_add(text.len() as u64, std::sync::atomic::Ordering::Relaxed);
    let execution = {
      let mut g = lock(&self.guarded);
      if let Some(execution) = g.execution_for(id) {
        Some(execution)
      } else {
        g.background.append(&text, MAX_BACKGROUND_OUTPUT_CHARS);
        None
      }
    };
    if let Some(execution) = execution {
      execution.emit(stream, text).await;
    }
  }

  /// display events: attachments, sent agent messages, late or live.
  async fn dispatch_display(&self, id: Option<&str>, data: &Value) {
    // A settled cell keeps receiving late agent messages via its handler.
    let Some(execution) = self.execution_for(id) else {
      self.dispatch_late_sent_agent_message(id, data);
      return;
    };
    let settled = lock(&execution.buffers).settled;
    if settled && self.dispatch_late_sent_agent_message(id, data) {
      return;
    }
    let attachment = match data
      .get(ATTACHMENT_DISPLAY_MIME)
      .and_then(parse_attachment_display)
    {
      Some(Err(_)) => {
        lock(&execution.buffers).status = ExecuteStatus::Error;
        execution
          .emit(
            StreamName::Stderr,
            format!("attachment dropped: exceeds {MAX_ATTACHMENT_DATA_CHARS} base64 chars\n"),
          )
          .await;
        None
      }
      Some(Ok(attachment)) => Some(attachment),
      None => None,
    };
    let mut buffers = lock(&execution.buffers);
    if let Some(attachment) = attachment {
      buffers.attachments.push(attachment);
    }
    if let Some(message) = data
      .get(AGENT_MESSAGE_DISPLAY_MIME)
      .and_then(parse_sent_agent_message)
    {
      buffers.sent_agent_messages.push(message);
    }
    if let Some(payload) = data.get(BASH_COMMAND_DISPLAY_MIME) {
      if let (Some(command), Some(lines)) = (
        payload.get("command").and_then(Value::as_str),
        payload
          .get("lines")
          .and_then(Value::as_u64)
          .and_then(|lines| usize::try_from(lines).ok()),
      ) {
        let bash = buffers
          .bash_commands
          .get_or_insert_with(|| KernelBashCommands {
            first: command.to_string(),
            count: 0,
            lines: 0,
          });
        bash.count += 1;
        bash.lines += lines;
      }
    }
  }
}

impl Guarded {
  fn execution_for(&self, id: Option<&str>) -> Option<Arc<ActiveExecution>> {
    self
      .active_execution
      .as_ref()
      .filter(|execution| Some(execution.request_id.as_str()) == id)
      .cloned()
  }
}

impl ActiveExecution {
  /// One stdout/stderr chunk of this request, into its sink.
  async fn emit(&self, stream: StreamName, text: String) {
    match &self.opts.output {
      OutputSink::Retain => {
        let mut buffers = lock(&self.buffers);
        match stream {
          StreamName::Stdout => buffers.stdout.push_str(&text),
          StreamName::Stderr => buffers.stderr.push_str(&text),
        }
      }
      OutputSink::Forward(on_stream) => on_stream(text, stream).await,
    }
  }
}

#[cfg(test)]
mod tests {
  use std::sync::atomic::{AtomicUsize, Ordering};
  use std::sync::Arc;

  use super::*;
  use crate::kernel::manager::ReplKernelManager;
  use crate::kernel::shared::{BackgroundWorkSettledCallback, KernelManagerOptions};
  use crate::platform::process::Signal;
  use serde_json::json;

  /// The real stream callback may start a spill, but creating/writing its
  /// artifact must not pin the protocol consumer. Result publication has
  /// its own ordered flush barrier, outside the output mutex.
  #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
  async fn a_paused_artifact_does_not_block_host_or_done_dispatch_and_flushes_before_publication() {
    use std::sync::{mpsc, Mutex};
    use std::time::{Duration, Instant};

    use eukhe_durable::harness::types::OutputRetain;
    use eukhe_durable::harness::{OutputLimits, Truncation};
    use futures::FutureExt;
    use tokio::sync::{oneshot, Notify};

    use crate::durable::bounded_output::BoundedOutput;
    use crate::kernel::protocol::RequestOrigin;
    use crate::kernel::shared::{host_handler, ExecuteOptions, HostRequestHandlers};

    struct PausedFlush {
      file: std::io::BufWriter<std::fs::File>,
      entered: Option<oneshot::Sender<()>>,
      release: mpsc::Receiver<()>,
    }

    impl std::io::Write for PausedFlush {
      fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        std::io::Write::write(&mut self.file, bytes)
      }

      fn flush(&mut self) -> std::io::Result<()> {
        if let Some(entered) = self.entered.take() {
          entered.send(()).expect("flush observer");
          self.release.recv().expect("release flush");
        }
        std::io::Write::flush(&mut self.file)
      }
    }

    let dir = tempfile::TempDir::new().expect("artifact directory");
    let path = dir.path().join("tool-output").join("paused.txt");
    let (opening_tx, opening_rx) = oneshot::channel();
    let (open_tx, open_rx) = mpsc::sync_channel(1);
    let (flushing_tx, flushing_rx) = oneshot::channel();
    let (flush_tx, flush_rx) = mpsc::sync_channel(1);
    let mut output = BoundedOutput::in_session(
      Some(dir.path()),
      "paused",
      Truncation::On(OutputLimits {
        max_bytes: 32,
        max_lines: 8,
        retain: OutputRetain::Tail,
      }),
    );
    output.set_artifact_opener(Box::new(move |path| {
      opening_tx.send(()).expect("opening observer");
      open_rx.recv().expect("release artifact creation");
      std::fs::create_dir_all(path.parent().expect("artifact parent"))?;
      Ok(Box::new(PausedFlush {
        file: std::io::BufWriter::new(std::fs::File::create(path)?),
        entered: Some(flushing_tx),
        release: flush_rx,
      }))
    }));
    let output = Arc::new(output);
    let host_called = Arc::new(Notify::new());
    let mut host_handlers = HostRequestHandlers::new();
    host_handlers.register(
      "probe",
      host_handler({
        let host_called = Arc::clone(&host_called);
        move |_| {
          let host_called = Arc::clone(&host_called);
          async move {
            host_called.notify_one();
            Ok(json!({}))
          }
        }
      }),
    );
    let manager = ReplKernelManager::new(KernelManagerOptions {
      host_handlers,
      ..Default::default()
    });
    let (result_tx, result_rx) = oneshot::channel();
    let on_stream: crate::kernel::shared::StreamCallback = {
      let output = Arc::clone(&output);
      Arc::new(move |text: String, _: StreamName| {
        let output = Arc::clone(&output);
        Box::pin(async move { output.push(&text).await })
      })
    };
    lock(&manager.inner.guarded).active_execution = Some(Arc::new(ActiveExecution {
      request_id: "cell".to_owned(),
      code: Arc::from(""),
      started: Instant::now(),
      opts: ExecuteOptions {
        output: OutputSink::Forward(on_stream),
        ..Default::default()
      },
      invalidates_capture: false,
      buffers: Mutex::new(super::super::ExecBuffers::default()),
      result_tx: Mutex::new(Some(result_tx)),
    }));
    let first = "α\n".repeat(16);
    let last = "tail β\n";
    let expected = first.clone() + last;
    let dispatch = {
      let manager = manager.clone();
      tokio::spawn(async move {
        manager
          .inner
          .handle_event(Event::Stdout {
            id: Some("cell".to_owned()),
            text: first,
          })
          .await;
        manager
          .inner
          .handle_event(Event::Stderr {
            id: Some("cell".to_owned()),
            text: last.to_owned(),
          })
          .await;
        manager
          .inner
          .handle_event(Event::HostRequest {
            id: "host".to_owned(),
            data: json!({ "type": "probe" }),
            origin: RequestOrigin::Cell(Some("cell".to_owned())),
          })
          .await;
        manager
          .inner
          .handle_event(Event::Result {
            id: "cell".to_owned(),
            text: "value".to_owned(),
          })
          .await;
        manager
          .inner
          .handle_event(Event::Done {
            id: "cell".to_owned(),
            fields: json!({"status": "ok"}),
          })
          .await;
      })
    };
    let limit = Duration::from_secs(2);
    tokio::time::timeout(limit, opening_rx)
      .await
      .expect("writer started")
      .expect("opening");
    tokio::time::timeout(limit, host_called.notified())
      .await
      .expect("host dispatch before disk");
    let result = tokio::time::timeout(limit, result_rx)
      .await
      .expect("done dispatch before disk")
      .expect("result channel")
      .expect("cell result");
    tokio::time::timeout(limit, dispatch)
      .await
      .expect("protocol dispatch finished")
      .expect("dispatch");
    assert_eq!(result.result.result.as_deref(), Some("value"));
    assert!(
      !path.exists(),
      "creation remains paused after host and done"
    );
    let projection = output.projection();
    tokio::pin!(projection);
    assert!(
      projection.as_mut().now_or_never().is_none(),
      "must await artifact creation"
    );
    open_tx.send(()).expect("release creation");
    tokio::time::timeout(limit, flushing_rx)
      .await
      .expect("flush started")
      .expect("flushing");
    assert!(
      projection.as_mut().now_or_never().is_none(),
      "must await flush"
    );
    // The barrier does not hold cell_output's mutex while storage is paused.
    assert_eq!(output.bytes(), expected.len() as u64);
    flush_tx.send(()).expect("release flush");
    let (text, diagnostic) = tokio::time::timeout(limit, projection)
      .await
      .expect("flushed projection");
    let diagnostic = diagnostic.expect("bounded output");
    assert_eq!(diagnostic.artifact.as_deref(), path.to_str());
    assert_eq!(
      std::fs::read(&path).expect("complete artifact"),
      expected.as_bytes()
    );
    assert_eq!(
      text.len() as u64 + diagnostic.omitted.expect("omitted counts").bytes,
      expected.len() as u64,
    );
  }

  #[tokio::test]
  async fn teardown_resets_pending_background_count() {
    let manager = ReplKernelManager::new(KernelManagerOptions::default());
    manager
      .inner
      .route_stream(
        None,
        StreamName::Stdout,
        "é".repeat(MAX_BACKGROUND_OUTPUT_CHARS),
      )
      .await;
    manager.inner.cleanup_resources(Signal::Term);
    manager
      .inner
      .route_stream(None, StreamName::Stdout, "new🍁".to_owned())
      .await;
    let pending = lock(&manager.inner.guarded);
    assert_eq!(
      pending.background,
      super::super::Background {
        text: "new🍁".to_owned(),
        chars: 4,
        ..Default::default()
      }
    );
  }

  /// H5: output a kernel's detached cell prints (stream text owned by no
  /// active cell, or by the cell) moves the job progress token; a kernel
  /// that prints nothing leaves it still.
  #[tokio::test]
  async fn stream_output_moves_the_job_progress() {
    let manager = ReplKernelManager::new(KernelManagerOptions::default());
    let before = manager.job_output_progress().await;
    assert_eq!(manager.job_output_progress().await, before);
    manager
      .inner
      .handle_event(Event::Stdout {
        id: Some("detached-cell".to_owned()),
        text: "compiling 3/40\n".to_owned(),
      })
      .await;
    let after = manager.job_output_progress().await;
    assert_ne!(after, before);
    manager
      .inner
      .handle_event(Event::Stderr {
        id: None,
        text: "warning\n".to_owned(),
      })
      .await;
    assert_ne!(manager.job_output_progress().await, after);
  }

  /// The bash part of the job progress sums the running handles' output
  /// bytes only: a finished row the list drops must not read as output.
  #[test]
  fn running_output_bytes_counts_running_handles() {
    let list = json!({"activities": [
        {"id": "a", "status": "running", "outputBytes": 40},
        {"id": "b", "status": "finished", "outputBytes": 900},
        {"id": "c", "status": "running", "outputBytes": 2},
        {"id": "d", "status": "running"},
    ]});
    assert_eq!(super::super::running_output_bytes(&list), 42);
    assert_eq!(super::super::running_output_bytes(&json!({})), 0);
  }

  /// Deliver one bash-activity display event into the manager (the
  /// kernel's activity track).
  async fn deliver_activity(manager: &ReplKernelManager, activity: serde_json::Value) {
    let mut data = serde_json::Map::new();
    data.insert(BASH_ACTIVITY_DISPLAY_MIME.to_string(), activity);
    manager
      .inner
      .handle_event(Event::Display {
        id: None,
        data: Value::Object(data),
      })
      .await;
  }

  /// One settlement counter wired as the manager's
  /// `on_background_work_settled` callback.
  fn settlement_counter() -> (Arc<AtomicUsize>, BackgroundWorkSettledCallback) {
    let fired = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&fired);
    (
      fired,
      Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
      }),
    )
  }

  #[tokio::test]
  async fn background_work_settlement_fires_once_and_ignores_malformed_releases() {
    let (fired, on_settled) = settlement_counter();
    let manager = ReplKernelManager::new(KernelManagerOptions {
      on_background_work_settled: Some(on_settled),
      ..Default::default()
    });
    let activity = json!({ "id": "a".repeat(32), "pid": 42, "active": true });
    deliver_activity(&manager, activity).await;
    assert!(manager.has_background_work());
    assert_eq!(fired.load(Ordering::SeqCst), 0);
    // Malformed or mismatched releases never settle the track (the
    // TS validation rows): a zero/negative pid, a missing active flag,
    // an unknown id, and an unrelated display payload all leave the
    // handle live.
    for release in [
      json!({ "id": "a".repeat(32), "pid": 0, "active": false }),
      json!({ "id": "a".repeat(32), "pid": -1, "active": false }),
      json!({ "id": "a".repeat(32), "pid": 42 }),
      json!({ "id": "b".repeat(32), "pid": 42, "active": false }),
      json!({ "id": "a".repeat(32), "pid": 7, "active": false }),
    ] {
      deliver_activity(&manager, release).await;
      assert!(manager.has_background_work());
      assert_eq!(fired.load(Ordering::SeqCst), 0);
    }
    manager
      .inner
      .handle_event(Event::Display {
        id: None,
        data: json!({ "text/plain": "p" }),
      })
      .await;
    assert!(manager.has_background_work());
    // The matching release settles the track exactly once.
    deliver_activity(
      &manager,
      json!({ "id": "a".repeat(32), "pid": 42, "active": false }),
    )
    .await;
    assert!(!manager.has_background_work());
    assert_eq!(fired.load(Ordering::SeqCst), 1);
    // An already-empty track never re-fires, teardown included.
    deliver_activity(
      &manager,
      json!({ "id": "a".repeat(32), "pid": 42, "active": false }),
    )
    .await;
    manager.inner.cleanup_resources(Signal::Term);
    assert_eq!(fired.load(Ordering::SeqCst), 1);
  }

  /// A quiescence wait holds while a background job runs and resolves
  /// on its settlement, without polling the count.
  #[tokio::test]
  async fn background_jobs_settled_waits_for_the_last_job() {
    let manager = ReplKernelManager::new(KernelManagerOptions::default());
    manager.background_jobs_settled().await;
    for id in ["a", "b"] {
      deliver_activity(
        &manager,
        json!({ "id": id.repeat(32), "pid": 42, "active": true }),
      )
      .await;
    }
    assert_eq!(manager.background_job_count(), 2);
    let waiter = tokio::spawn({
      let manager = manager.clone();
      async move { manager.background_jobs_settled().await }
    });
    deliver_activity(
      &manager,
      json!({ "id": "a".repeat(32), "pid": 42, "active": false }),
    )
    .await;
    assert_eq!(manager.background_job_count(), 1);
    tokio::task::yield_now().await;
    assert!(!waiter.is_finished(), "one job still runs");
    deliver_activity(
      &manager,
      json!({ "id": "b".repeat(32), "pid": 42, "active": false }),
    )
    .await;
    waiter
      .await
      .expect("the wait resolves once the last job settles");
    assert_eq!(manager.background_job_count(), 0);
  }

  #[tokio::test]
  async fn teardown_with_live_handles_settles_once() {
    let (fired, on_settled) = settlement_counter();
    let manager = ReplKernelManager::new(KernelManagerOptions {
      on_background_work_settled: Some(on_settled),
      ..Default::default()
    });
    for (id, pid) in [("a", 42), ("b", 43)] {
      deliver_activity(
        &manager,
        json!({ "id": id.repeat(32), "pid": pid, "active": true }),
      )
      .await;
    }
    assert!(manager.has_background_work());
    // Teardown kills the handles with the kernel, so owed continuations
    // waiting on them must hear the settlement once before it is lost.
    manager.inner.cleanup_resources(Signal::Term);
    assert!(!manager.has_background_work());
    assert_eq!(fired.load(Ordering::SeqCst), 1);
    // A second teardown over the already-empty track fires nothing.
    manager.inner.cleanup_resources(Signal::Kill);
    assert_eq!(fired.load(Ordering::SeqCst), 1);
  }

  #[tokio::test]
  async fn a_panic_in_the_settlement_callback_neither_breaks_the_event_path_nor_the_teardown() {
    let manager = ReplKernelManager::new(KernelManagerOptions {
      on_background_work_settled: Some(Arc::new(|| panic!("settlement callback failed"))),
      ..Default::default()
    });
    deliver_activity(
      &manager,
      json!({ "id": "a".repeat(32), "pid": 42, "active": true }),
    )
    .await;
    assert!(manager.has_background_work());
    // The settlement is recorded on the map either way; the callback's
    // panic lands in the diagnostics tail instead of unwinding through
    // the event path or the teardown.
    deliver_activity(
      &manager,
      json!({ "id": "a".repeat(32), "pid": 42, "active": false }),
    )
    .await;
    assert!(!manager.has_background_work());
    deliver_activity(
      &manager,
      json!({ "id": "b".repeat(32), "pid": 43, "active": true }),
    )
    .await;
    manager.inner.cleanup_resources(Signal::Term);
    assert!(manager
      .kernel_stderr()
      .contains("background work settled callback failed"));
  }
}
