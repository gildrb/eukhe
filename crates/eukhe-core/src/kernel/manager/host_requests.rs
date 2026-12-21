//! Host request handling: execute-side requests answered by the host
//! (harness/directors/etc.) and their settle/exit waits.

use std::future::Future;
use std::pin::Pin;

use super::frames::Refusal;
use super::{anyhow, json, lock, ActiveExecution, Arc, Duration, HostRequestPayload, Inner, Value};
use crate::kernel::protocol::RequestOrigin;
use crate::kernel::shared::{
  host_request_type, host_request_unavailable, HostHandlerFuture, KernelCallContext,
  KernelHostRequest,
};
use crate::kernel::transport::KernelTransport;

/// The `version` of an `fs.*` rejection the kernel transport answers: a
/// sandbox path outside every shared mount.
const FS_TRANSPORT_VERSION: &str = "transport@1";

/// The cell source attached to a host request is capped at this many
/// characters (TS #2475: `MAX_CELL_SOURCE_CHARS`, repl-manager.ts:81-82):
/// the spawning cell's source rides on every host request it triggers, and
/// an uncapped multi-KB cell re-shipped per progress note (and persisted
/// per child as spawn code) dwarfs the request it tags.
const MAX_CELL_SOURCE_CHARS: usize = 2 * 1024;

/// Cap a cell source for host-request attachment: a source within the cap
/// passes verbatim; a longer one keeps the first `MAX_CELL_SOURCE_CHARS`
/// characters and carries the truncation marker so the consumer knows the
/// prefix is partial (TS repl-manager.ts:110-111's cap helper).
pub(super) fn cap_cell_source(code: &str) -> std::borrow::Cow<'_, str> {
  let mut tail = code.chars();
  tail.nth(MAX_CELL_SOURCE_CHARS - 1);
  if tail.as_str().is_empty() {
    std::borrow::Cow::Borrowed(code)
  } else {
    let head = &code[..code.len() - tail.as_str().len()];
    std::borrow::Cow::Owned(format!(
      "{head}\n[... cell source truncated at {MAX_CELL_SOURCE_CHARS} chars ...]"
    ))
  }
}

/// The host requests that block their cell until the agent's work settles:
/// a call whose executing cell is in one does not detach at its budget.
const BLOCKING_WAITS: [&str; 2] = ["jobs.wait", "rlm.collect"];

/// One blocking wait of the executing cell, counted while its handler
/// runs (also when its task is aborted).
struct BlockingWait(Arc<Inner>);

impl BlockingWait {
  fn of(inner: &Arc<Inner>, data: &Value) -> Option<Self> {
    let blocking = data
      .get("type")
      .and_then(Value::as_str)
      .is_some_and(|kind| BLOCKING_WAITS.contains(&kind));
    // A detached cell's call already settled: nothing holds it.
    let executing = lock(&inner.guarded)
      .active_execution
      .as_ref()
      .is_some_and(|e| !e.opts.call_detached());
    (blocking && executing).then(|| {
      inner.blocking_waits.send_modify(|held| *held += 1);
      Self(Arc::clone(inner))
    })
  }
}

impl Drop for BlockingWait {
  fn drop(&mut self) {
    self
      .0
      .blocking_waits
      .send_modify(|held| *held = held.saturating_sub(1));
  }
}

/// Validated payload and the execution context captured for this request.
struct PreparedHostRequest {
  request_type: String,
  payload: serde_json::Map<String, Value>,
  cell_source_code: Option<Arc<str>>,
  call: Option<KernelCallContext>,
  signal: Option<crate::kernel::cancellation::AbortSignal>,
}

impl PreparedHostRequest {
  fn dispatch(self, inner: &Inner) -> anyhow::Result<HostHandlerFuture> {
    if let Some(dispatch) = inner.options.host_handlers.dispatch() {
      Ok(dispatch.dispatch(KernelHostRequest {
        request_type: self.request_type,
        data: Value::Object(self.payload),
        cell_source_code: self.cell_source_code.as_deref().map(str::to_owned),
        call: self.call,
        signal: self.signal,
      }))
    } else {
      let handler = inner
        .options
        .host_handlers
        .get(&self.request_type)
        .ok_or_else(|| host_request_unavailable(&self.request_type))?;
      Ok(handler(HostRequestPayload {
        data: Value::Object(self.payload),
        cell_source_code: None,
      }))
    }
  }
}

/// Constructed at parsed ingress for jobs.wait: its unpolled future owns
/// the registration, and dropping a buffered action releases it.
pub(super) type PreparedHostRequestTask = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Parsed ingress may already have seen this cell's done frame while its
/// earlier output still awaits capacity. Never attach that settled call.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HostAttribution {
  Live,
  Settled,
}

// ---------------------------------------------------------------------------
// Host requests
// ---------------------------------------------------------------------------

impl Inner {
  /// Run one host request the gate served (`frames.rs`) on its handler
  /// and send its one reply over the protocol.
  pub(crate) fn start_host_request(
    self: &Arc<Self>,
    request_id: String,
    data: Value,
    origin: RequestOrigin,
  ) {
    let task = self.prepare_host_request_task(request_id, data, origin, HostAttribution::Live);
    self.start_prepared_host_request(task);
  }

  pub(super) fn prepare_host_request_task(
    self: &Arc<Self>,
    request_id: String,
    data: Value,
    origin: RequestOrigin,
    attribution: HostAttribution,
  ) -> PreparedHostRequestTask {
    let held = match attribution {
      HostAttribution::Live => BlockingWait::of(self, &data),
      HostAttribution::Settled => None,
    };
    let is_wait = data.get("type").and_then(Value::as_str) == Some("jobs.wait");
    // Keep the original child's lifetime, not a later replacement kernel's.
    let wait_exit = if is_wait {
      lock(&self.child)
        .as_ref()
        .map(|child| child.exit_rx.clone())
    } else {
      None
    };
    // Only the wait's bounded in-memory registration runs at ordered ingress.
    // Its future owns that registration before another frame can be dispatched;
    // target resolution and every other handler remain on their spawned task.
    let response: anyhow::Result<HostHandlerFuture> = if is_wait {
      self
        .prepare_host_request(data, &origin, attribution)
        .and_then(|request| request.dispatch(self))
    } else {
      let inner = Arc::clone(self);
      Ok(Box::pin(async move {
        inner.handle_host_request(data, &origin).await
      }))
    };
    let inner = Arc::clone(self);
    Box::pin(async move {
      let _held = held;
      let response = async move {
        match response {
          Ok(response) => response.await,
          Err(error) => Err(error),
        }
      };
      let result = if let Some(mut exit) = wait_exit {
        tokio::select! {
          biased;
          _ = exit.wait_for(Option::is_some) => return,
          result = response => result,
        }
      } else {
        response.await
      };
      inner.send_host_reply(&request_id, result).await;
    })
  }

  pub(super) fn start_prepared_host_request(&self, task: PreparedHostRequestTask) {
    let task = tokio::spawn(task);
    let mut g = lock(&self.guarded);
    // Completed task handles are dropped so the inflight set stays bounded.
    g.host_inflight.retain(|handle| !handle.is_finished());
    g.host_inflight.push(task);
  }

  /// Send the one reply to host request `request_id`: its handler's
  /// result, or the error of a failed request (rendered with its chain,
  /// the reply frame's `error` text).
  #[tracing::instrument(level = "debug", skip(self, reply))]
  pub(crate) async fn send_host_reply(&self, request_id: &str, reply: anyhow::Result<Value>) {
    let data = match reply {
      Ok(result) => json!({ "status": "ok", "result": result }),
      Err(error) => {
        let error = format!("{error:#}");
        self.append_diagnostic(&format!("host request failed for {request_id}: {error}"));
        json!({ "status": "error", "error": error })
      }
    };
    self.write_host_reply(request_id, data).await;
  }

  /// Send the one reply to a host request the gate refused
  /// ([`Refusal::reply`]).
  #[tracing::instrument(level = "debug", skip(self))]
  pub(crate) async fn send_host_refusal(&self, request_id: &str, refusal: &Refusal) {
    self.append_diagnostic(&format!("host request refused for {request_id}: {refusal}"));
    self.write_host_reply(request_id, refusal.reply()).await;
  }

  async fn write_host_reply(&self, request_id: &str, data: Value) {
    let frame = json!({ "type": "host_reply", "id": request_id, "data": data });
    if let Err(error) = self.write_line(&frame).await {
      self.append_diagnostic(&format!(
        "failed to send host request reply for {request_id}: {error:#}"
      ));
    }
  }

  fn prepare_host_request(
    &self,
    data: Value,
    origin: &RequestOrigin,
    attribution: HostAttribution,
  ) -> anyhow::Result<PreparedHostRequest> {
    let Value::Object(mut payload) = data else {
      return Err(anyhow!("host request payload must be an object"));
    };
    let request_type = host_request_type(&payload)
      .ok_or_else(|| anyhow!("host request payload must have a string type"))?
      .to_owned();
    // Tag the request with the cell that triggered it. A blocking call is
    // still the in-flight execution; detached spawns fire after the
    // scheduling cell goes idle, so fall back to that last cell's source.
    // The durable call context only rides an active execution whose call
    // has not settled: a settled call's API rejects every operation, and
    // a detached cell's call settled at the blocking budget. The cell's
    // stop signal rides with its call, and only on a request the cell
    // sent itself (its code or a task it created): a task an earlier
    // cell left running is not stopped with this cell. A runtime that
    // names no sender is taken to be the executing cell.
    let (cell_source_code, call, signal) = {
      let g = lock(&self.guarded);
      let active = g.active_execution.as_ref();
      let attached = active
        .filter(|_| attribution == HostAttribution::Live)
        .filter(|e| !e.opts.call_detached())
        .filter(|e| e.opts.call.is_some());
      let sent_by_it = |e: &&Arc<ActiveExecution>| match origin {
        RequestOrigin::Unstated => true,
        RequestOrigin::Cell(cell) => cell.as_deref() == Some(e.request_id.as_str()),
      };
      (
        active
          .map(|e| &e.code)
          .or(g.last_cell_code.as_ref())
          .cloned(),
        attached.and_then(|e| e.opts.call.clone()),
        attached
          .filter(sent_by_it)
          .and_then(|e| e.opts.signal.clone()),
      )
    };
    if let Some(code) = &cell_source_code {
      payload.insert(
        "cellSourceCode".to_string(),
        Value::String(code.to_string()),
      );
    }
    Ok(PreparedHostRequest {
      request_type,
      payload,
      cell_source_code,
      call,
      signal,
    })
  }

  async fn handle_host_request(
    &self,
    data: Value,
    origin: &RequestOrigin,
  ) -> anyhow::Result<Value> {
    let mut request = self.prepare_host_request(data, origin, HostAttribution::Live)?;
    // A wrapped kernel's `fs.*` paths are the sandbox's: they reach the
    // handler as the host's, through the shared mounts, and the reply's
    // paths go back as the sandbox's. A path outside every mount is
    // refused here as the fs functions' typed rejection (`FsError`
    // with reason `outside` in the kernel); no handler runs.
    let path_map = match &self.options.transport {
      KernelTransport::Wrapped(wrapper) if request.request_type.starts_with("fs.") => {
        Some(&wrapper.path_map)
      }
      KernelTransport::Wrapped(_) | KernelTransport::Local => None,
    };
    if let Some(path_map) = path_map {
      if let Err(error) = path_map.fs_request_to_host(&request.request_type, &mut request.payload) {
        return Ok(json!({
            "outcome": "rejected",
            "version": FS_TRANSPORT_VERSION,
            "reason": "outside",
            "message": format!("{}: {error}", request.request_type),
        }));
      }
    }
    let mut result = request.dispatch(self)?.await?;
    if let Some(path_map) = path_map {
      path_map.fs_reply_to_sandbox(&mut result);
    }
    Ok(result)
  }

  /// Wait (bounded) for the in-flight host request tasks to settle.
  pub(crate) async fn wait_for_host_requests_to_settle(
    &self,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    timeout_ms: u64,
  ) {
    let all = async {
      for task in tasks {
        let _ = task.await;
      }
    };
    if tokio::time::timeout(Duration::from_millis(timeout_ms), all)
      .await
      .is_err()
    {
      self.append_diagnostic(&format!(
        "timed out waiting {timeout_ms}ms for host request task(s) during shutdown"
      ));
    }
  }

  pub(crate) async fn wait_for_kernel_exit(&self) {
    let exit_rx = lock(&self.child)
      .as_ref()
      .map(|child| child.exit_rx.clone());
    if let Some(mut exit_rx) = exit_rx {
      let _ = exit_rx.wait_for(Option::is_some).await;
    }
  }
}
#[cfg(test)]
mod tests {
  use super::*;

  fn waiting_manager(
    host_handlers: crate::kernel::shared::HostRequestHandlers,
  ) -> super::super::ReplKernelManager {
    let manager =
      super::super::ReplKernelManager::new(crate::kernel::shared::KernelManagerOptions {
        host_handlers,
        ..Default::default()
      });
    let (result_tx, _result_rx) = tokio::sync::oneshot::channel();
    lock(&manager.inner.guarded).active_execution = Some(Arc::new(ActiveExecution {
      request_id: "cell".to_owned(),
      code: Arc::from(""),
      started: std::time::Instant::now(),
      opts: crate::kernel::shared::ExecuteOptions::default(),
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
    let callback: crate::kernel::shared::StreamCallback = {
      let release = Arc::clone(&release);
      Arc::new(move |_: String, _| {
        let release = Arc::clone(&release);
        Box::pin(async move { release.notified().await })
      })
    };
    let mut guarded = lock(&manager.inner.guarded);
    let execution = Arc::get_mut(guarded.active_execution.as_mut().expect("active cell"))
      .expect("unique execution");
    execution.opts.output = crate::kernel::shared::OutputSink::Forward(callback);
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
    use crate::kernel::shared::{host_handler, HostRequestHandlers};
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
    use crate::kernel::shared::{host_handler, HostRequestHandlers};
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
      .handle_event(crate::kernel::protocol::Event::HostRequest {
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
    use crate::kernel::shared::{host_handler, HostRequestHandlers};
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
    use crate::kernel::shared::{host_handler, HostRequestHandlers};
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
    use crate::kernel::shared::{host_handler, HostRequestHandlers};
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
    use crate::kernel::shared::{host_handler, HostRequestHandlers};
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
}
