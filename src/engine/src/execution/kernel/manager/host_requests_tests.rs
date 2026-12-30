use super::*;

fn waiting_manager(
  host_handlers: crate::execution::kernel::shared::HostRequestHandlers,
) -> super::super::ReplKernelManager {
  let manager =
    super::super::ReplKernelManager::new(crate::execution::kernel::shared::KernelManagerOptions {
      host_handlers,
      ..Default::default()
    });
  let (result_tx, _result_rx) = tokio::sync::oneshot::channel();
  lock(&manager.inner.guarded).active_execution = Some(Arc::new(ActiveExecution {
    request_id: "cell".to_owned(),
    code: Arc::from(""),
    started: std::time::Instant::now(),
    opts: crate::execution::kernel::shared::ExecuteOptions::default(),
    invalidates_capture: false,
    buffers: std::sync::Mutex::new(super::super::ExecBuffers::default()),
    result_tx: std::sync::Mutex::new(Some(result_tx)),
  }));
  manager
}

struct Registration(Arc<std::sync::atomic::AtomicUsize>);

impl Registration {
  fn new(open: &Arc<std::sync::atomic::AtomicUsize>) -> Self {
    open.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    Self(Arc::clone(open))
  }
}

impl Drop for Registration {
  fn drop(&mut self) {
    self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
  }
}

fn pause_stream(manager: &super::super::ReplKernelManager) -> Arc<tokio::sync::Notify> {
  let release = Arc::new(tokio::sync::Notify::new());
  let callback: crate::execution::kernel::shared::StreamCallback = {
    let release = Arc::clone(&release);
    Arc::new(move |_: String, _| {
      let release = Arc::clone(&release);
      Box::pin(async move { release.notified().await })
    })
  };
  let mut guarded = lock(&manager.inner.guarded);
  let execution = Arc::get_mut(guarded.active_execution.as_mut().expect("active cell"))
    .expect("unique execution");
  execution.opts.output = crate::execution::kernel::shared::OutputSink::Forward(callback);
  release
}

fn parsed_wait_batch(
  manager: &super::super::ReplKernelManager,
) -> std::collections::VecDeque<super::super::startup::IngressAction> {
  use super::super::frames::{FrameSplitter, Gate, MAX_PROTOCOL_LINE_BYTES};
  let bytes = concat!(
    "{\"event\":\"stdout\",\"id\":\"cell\",\"text\":\"hold\"}\n",
    "{\"event\":\"host_request\",\"id\":\"wait\",\"data\":{\"type\":\"jobs.wait\"}}\n",
  );
  let (actions, poisoned) = manager.inner.prepare_protocol_batch(
    &mut FrameSplitter::new(MAX_PROTOCOL_LINE_BYTES),
    &mut Gate::new(MAX_PROTOCOL_LINE_BYTES),
    bytes.as_bytes(),
    true,
  );
  assert!(!poisoned);
  actions
}

#[test]
fn an_ingress_done_or_fault_does_not_attach_a_later_wait_to_the_live_call() {
  use super::super::frames::{FrameSplitter, Gate, MAX_PROTOCOL_LINE_BYTES};
  use crate::execution::kernel::shared::{host_handler, HostRequestHandlers};
  use std::sync::atomic::{AtomicUsize, Ordering};
  for (prefix, registrations) in [
    (
      "{\"event\":\"done\",\"id\":\"cell\",\"status\":\"ok\"}\n",
      1,
    ),
    ("not json\n", 0),
  ] {
    let open = Arc::new(AtomicUsize::new(0));
    let mut handlers = HostRequestHandlers::new();
    handlers.register(
      "jobs.wait",
      host_handler({
        let open = Arc::clone(&open);
        move |_| {
          let registration = Registration::new(&open);
          async move {
            let _registration = registration;
            std::future::pending::<anyhow::Result<Value>>().await
          }
        }
      }),
    );
    let manager = waiting_manager(handlers);
    let bytes = format!(
        "{prefix}{{\"event\":\"host_request\",\"id\":\"wait\",\"data\":{{\"type\":\"jobs.wait\"}}}}\n",
      );
    let (actions, _) = manager.inner.prepare_protocol_batch(
      &mut FrameSplitter::new(MAX_PROTOCOL_LINE_BYTES),
      &mut Gate::new(MAX_PROTOCOL_LINE_BYTES),
      bytes.as_bytes(),
      true,
    );
    assert_eq!(open.load(Ordering::SeqCst), registrations);
    assert_eq!(
      *manager.blocking_waits().borrow(),
      0,
      "earlier done/fault ends live attribution"
    );
    drop(actions);
    assert_eq!(
      open.load(Ordering::SeqCst),
      0,
      "buffer cancellation releases its registration"
    );
    assert!(lock(&manager.inner.guarded).host_inflight.is_empty());
  }
}

#[tokio::test(flavor = "current_thread")]
async fn a_wait_frame_registers_before_an_earlier_output_action_awaits_capacity() {
  use crate::execution::kernel::shared::{host_handler, HostRequestHandlers};
  use std::sync::atomic::{AtomicUsize, Ordering};
  let open = Arc::new(AtomicUsize::new(0));
  let event_target = Arc::new(std::sync::Mutex::new(
    None::<tokio::sync::oneshot::Sender<Value>>,
  ));
  let delivered = Arc::new(tokio::sync::Notify::new());
  let resolved = Arc::new(tokio::sync::Notify::new());
  let mut handlers = HostRequestHandlers::new();
  handlers.register(
    "jobs.wait",
    host_handler({
      let open = Arc::clone(&open);
      let event_target = Arc::clone(&event_target);
      let resolved = Arc::clone(&resolved);
      move |_| {
        let registration = Registration::new(&open);
        let (tx, rx) = tokio::sync::oneshot::channel();
        *lock(&event_target) = Some(tx);
        let resolved = Arc::clone(&resolved);
        async move {
          let _registration = registration;
          let result = rx.await.expect("one-shot completion is not lost");
          resolved.notify_one();
          Ok(result)
        }
      }
    }),
  );
  handlers.register(
    "jobs.wait_event",
    host_handler({
      let event_target = Arc::clone(&event_target);
      let delivered = Arc::clone(&delivered);
      move |_| {
        let target = lock(&event_target).take();
        let delivered = Arc::clone(&delivered);
        async move {
          if let Some(target) = target {
            target
              .send(json!({"end": "settled"}))
              .expect("registered wait");
          }
          delivered.notify_one();
          Ok(Value::Null)
        }
      }
    }),
  );
  let manager = waiting_manager(handlers);
  let release = pause_stream(&manager);
  let actions = parsed_wait_batch(&manager);
  let (_exit_tx, mut exit) = tokio::sync::watch::channel(None);
  let dispatch = manager.inner.dispatch_protocol_batch(actions, 0, &mut exit);
  tokio::pin!(dispatch);
  assert!(
    futures::poll!(&mut dispatch).is_pending(),
    "stream remains backpressured"
  );
  assert_eq!(
    open.load(Ordering::SeqCst),
    1,
    "parsed wait already owns registration"
  );
  manager
    .inner
    .handle_event(crate::execution::kernel::protocol::Event::HostRequest {
      id: "completion".to_owned(),
      data: json!({"type": "jobs.wait_event"}),
      origin: RequestOrigin::Unstated,
    })
    .await;
  let bound = Duration::from_secs(1);
  tokio::time::timeout(bound, delivered.notified())
    .await
    .expect("event delivered during pause");
  release.notify_one();
  tokio::time::timeout(bound, dispatch)
    .await
    .expect("ordered dispatch resumes");
  tokio::time::timeout(bound, resolved.notified())
    .await
    .expect("early event settles wait");
  let tasks = std::mem::take(&mut lock(&manager.inner.guarded).host_inflight);
  for task in tasks {
    tokio::time::timeout(bound, task)
      .await
      .expect("host task settles")
      .expect("host task");
  }
  assert_eq!(open.load(Ordering::SeqCst), 0);
  assert_eq!(*manager.blocking_waits().borrow(), 0);
}

#[tokio::test(flavor = "current_thread")]
async fn child_exit_releases_a_buffered_wait_while_prior_output_is_still_paused() {
  use crate::execution::kernel::shared::{host_handler, HostRequestHandlers};
  use std::sync::atomic::{AtomicUsize, Ordering};
  let open = Arc::new(AtomicUsize::new(0));
  let mut handlers = HostRequestHandlers::new();
  handlers.register(
    "jobs.wait",
    host_handler({
      let open = Arc::clone(&open);
      move |_| {
        let registration = Registration::new(&open);
        async move {
          let _registration = registration;
          std::future::pending::<anyhow::Result<Value>>().await
        }
      }
    }),
  );
  let manager = waiting_manager(handlers);
  let release = pause_stream(&manager);
  let actions = parsed_wait_batch(&manager);
  let (exited, mut exit) = tokio::sync::watch::channel(None);
  let dispatch = manager.inner.dispatch_protocol_batch(actions, 0, &mut exit);
  tokio::pin!(dispatch);
  assert!(futures::poll!(&mut dispatch).is_pending());
  assert_eq!(open.load(Ordering::SeqCst), 1);
  exited
    .send(Some(super::super::ExitInfo {
      code: Some(1),
      signal: None,
    }))
    .expect("child exit");
  assert!(
    futures::poll!(&mut dispatch).is_pending(),
    "already-read output is retained"
  );
  assert_eq!(
    open.load(Ordering::SeqCst),
    0,
    "unpolled wait dropped before storage resumes"
  );
  assert_eq!(*manager.blocking_waits().borrow(), 0);
  release.notify_one();
  tokio::time::timeout(Duration::from_secs(1), dispatch)
    .await
    .expect("output finishes");
  assert!(
    lock(&manager.inner.guarded).host_inflight.is_empty(),
    "wait body was never spawned"
  );
}

/// Aborting a spawned wait before its first poll must drop both owners:
/// its ingress registration and the active cell's blocking-wait hold.
#[tokio::test]
async fn an_unpolled_wait_releases_registration_and_blocking_accounting_on_abort() {
  use crate::execution::kernel::shared::{host_handler, HostRequestHandlers};
  use std::sync::atomic::{AtomicUsize, Ordering};

  let open = Arc::new(AtomicUsize::new(0));
  let mut handlers = HostRequestHandlers::new();
  handlers.register(
    "jobs.wait",
    host_handler({
      let open = Arc::clone(&open);
      move |_| {
        let registered = Registration::new(&open);
        async move {
          let _registered = registered;
          std::future::pending::<anyhow::Result<Value>>().await
        }
      }
    }),
  );
  let manager = waiting_manager(handlers);
  let held = manager.blocking_waits();
  manager.inner.start_host_request(
    "wait".to_owned(),
    json!({ "type": "jobs.wait" }),
    RequestOrigin::Unstated,
  );
  let task = lock(&manager.inner.guarded)
    .host_inflight
    .pop()
    .expect("wait task");
  // No yield: only ingress has run, never the handler's async body.
  assert_eq!(open.load(Ordering::SeqCst), 1);
  assert_eq!(*held.borrow(), 1);
  task.abort();
  assert!(task.await.expect_err("aborted task").is_cancelled());
  assert_eq!(open.load(Ordering::SeqCst), 0);
  assert_eq!(*held.borrow(), 0);
}

#[tokio::test]
async fn gated_wait_success_and_failure_release_registration_and_blocking_accounting() {
  use crate::execution::kernel::shared::{host_handler, HostRequestHandlers};
  use std::sync::atomic::{AtomicUsize, Ordering};

  for failed in [false, true] {
    let open = Arc::new(AtomicUsize::new(0));
    let resolving = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let mut handlers = HostRequestHandlers::new();
    handlers.register(
      "jobs.wait",
      host_handler({
        let open = Arc::clone(&open);
        let resolving = Arc::clone(&resolving);
        let release = Arc::clone(&release);
        move |_| {
          let registered = Registration::new(&open);
          let resolving = Arc::clone(&resolving);
          let release = Arc::clone(&release);
          async move {
            let _registered = registered;
            resolving.notify_one();
            release.notified().await;
            if failed {
              Err(anyhow!("target resolution failed"))
            } else {
              Ok(json!({ "end": "cancelled" }))
            }
          }
        }
      }),
    );
    let manager = waiting_manager(handlers);
    let held = manager.blocking_waits();
    manager.inner.start_host_request(
      "wait".to_owned(),
      json!({ "type": "jobs.wait" }),
      RequestOrigin::Unstated,
    );
    let bound = Duration::from_secs(1);
    tokio::time::timeout(bound, resolving.notified())
      .await
      .expect("resolving target");
    release.notify_one();
    let task = lock(&manager.inner.guarded)
      .host_inflight
      .pop()
      .expect("wait task");
    tokio::time::timeout(bound, task)
      .await
      .expect("prompt settlement")
      .expect("wait task");
    assert_eq!(open.load(Ordering::SeqCst), 0);
    assert_eq!(*held.borrow(), 0);
  }
}

#[tokio::test]
async fn a_crashed_kernel_drops_its_gated_wait_and_blocking_hold() {
  use crate::execution::kernel::shared::{host_handler, HostRequestHandlers};
  use std::sync::atomic::{AtomicUsize, Ordering};

  let open = Arc::new(AtomicUsize::new(0));
  let resolving = Arc::new(tokio::sync::Notify::new());
  let mut handlers = HostRequestHandlers::new();
  handlers.register(
    "jobs.wait",
    host_handler({
      let open = Arc::clone(&open);
      let resolving = Arc::clone(&resolving);
      move |_| {
        let registered = Registration::new(&open);
        let resolving = Arc::clone(&resolving);
        async move {
          let _registered = registered;
          resolving.notify_one();
          std::future::pending::<anyhow::Result<Value>>().await
        }
      }
    }),
  );
  let manager = waiting_manager(handlers);
  let (exited, exit_rx) = tokio::sync::watch::channel(None);
  *lock(&manager.inner.child) = Some(super::super::ChildHandle {
    pid: 0,
    stdin: Arc::new(tokio::sync::Mutex::new(None)),
    exit_rx,
    orphan_reap: super::super::OrphanReap::Stub,
  });
  let held = manager.blocking_waits();
  manager.inner.start_host_request(
    "wait".to_owned(),
    json!({ "type": "jobs.wait" }),
    RequestOrigin::Unstated,
  );
  let bound = Duration::from_secs(1);
  tokio::time::timeout(bound, resolving.notified())
    .await
    .expect("resolving target");
  exited
    .send(Some(super::super::ExitInfo {
      code: Some(1),
      signal: None,
    }))
    .expect("exit");
  let task = lock(&manager.inner.guarded)
    .host_inflight
    .pop()
    .expect("wait task");
  tokio::time::timeout(bound, task)
    .await
    .expect("prompt crash cleanup")
    .expect("wait task");
  assert_eq!(open.load(Ordering::SeqCst), 0);
  assert_eq!(*held.borrow(), 0);
}

fn marker() -> String {
  format!("\n[... cell source truncated at {MAX_CELL_SOURCE_CHARS} chars ...]")
}

#[test]
fn a_source_within_the_cap_attaches_verbatim() {
  let code = "x".repeat(MAX_CELL_SOURCE_CHARS);
  assert_eq!(cap_cell_source(&code), code);
}

#[test]
fn an_oversized_source_keeps_the_prefix_and_carries_the_marker() {
  let code = "x".repeat(MAX_CELL_SOURCE_CHARS + 1);
  let capped = cap_cell_source(&code);
  let expected = format!("{}{}", "x".repeat(MAX_CELL_SOURCE_CHARS), marker());
  assert_eq!(capped, expected);
}

#[test]
fn a_short_source_is_untouched() {
  let code = "print(1)";
  assert_eq!(cap_cell_source(code), code);
}

#[test]
fn the_cap_lands_on_a_character_boundary() {
  // A multi-byte tail: the cap must slice by characters, never split one.
  let code = format!("{}{}", "é".repeat(MAX_CELL_SOURCE_CHARS), "é");
  let capped = cap_cell_source(&code);
  assert!(capped.starts_with(&"é".repeat(MAX_CELL_SOURCE_CHARS)));
  assert!(capped.ends_with(&marker()));
}
