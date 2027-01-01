use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::*;
use crate::execution::kernel::manager::ReplKernelManager;
use crate::execution::kernel::shared::{BackgroundWorkSettledCallback, KernelManagerOptions};
use eukhe_platform::subprocess::Signal;
use serde_json::json;

#[test]
fn result_overflow_discards_partial_value_and_rejects_later_frames() {
  let mut buffers = super::super::ExecBuffers {
    result: Some("partial".to_owned()),
    result_bytes: CELL_OUTPUT_LIMIT - 4,
    ..Default::default()
  };
  assert!(buffers.accept_result("éé"));
  assert!(!buffers.accept_result("x"));
  assert!(!buffers.accept_result(""));
  assert_eq!(buffers.status, ExecuteStatus::Error);
  assert_eq!(buffers.result, None);
  assert!(buffers
    .error
    .expect("limit error")
    .evalue
    .contains("32 MiB"));
}

#[test]
fn aggregate_attachment_limit_includes_metadata_and_empty_attachments() {
  let mut buffers = super::super::ExecBuffers {
    attachment_bytes: CELL_OUTPUT_LIMIT
      - std::mem::size_of::<super::super::KernelAttachment>()
      - 10,
    ..Default::default()
  };
  let payload = json!({"mime_type":"a/b","path":"abc","data":"AAAA"});
  assert!(buffers.accept_attachment(&payload));
  assert!(!buffers.accept_attachment(&json!({"mime_type":"","data":""})));
  assert_eq!(buffers.status, ExecuteStatus::Error);
  assert!(buffers
    .error
    .expect("limit error")
    .evalue
    .contains("Attachment"));
}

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

  use crate::execution::bounded_output::BoundedOutput;
  use crate::execution::kernel::protocol::RequestOrigin;
  use crate::execution::kernel::shared::{host_handler, ExecuteOptions, HostRequestHandlers};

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
  let on_stream: crate::execution::kernel::shared::StreamCallback = {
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
