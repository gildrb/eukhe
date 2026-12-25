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
    matches!((blocking, executing), (true, true)).then(|| {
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
      let Some(handler) = inner.options.host_handlers.get(&self.request_type) else {
        return Err(::core::convert::Into::into(host_request_unavailable(
          &self.request_type,
        )));
      };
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
        let response = response?;
        response.await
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
    let data = reply.map_or_else(
      |error| {
        let error = format!("{error:#}");
        self.append_diagnostic(&format!("host request failed for {request_id}: {error}"));
        json!({ "status": "error", "error": error })
      },
      |result| json!({ "status": "ok", "result": result }),
    );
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
    let (cell_source_code, call, signal) = {
      let g = lock(&self.guarded);
      let active = g.active_execution.as_ref();
      let attached = active
        .filter(|_| attribution == HostAttribution::Live)
        .filter(|e| !e.opts.call_detached())
        .filter(|e| e.opts.call.is_some());
      let sent_by_it = |e: &&Arc<ActiveExecution>| {
        matches!(origin, RequestOrigin::Unstated)
          || matches!(
            origin,
            RequestOrigin::Cell(cell) if cell.as_deref() == Some(e.request_id.as_str())
          )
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
      KernelTransport::Wrapped(wrapper) => request
        .request_type
        .starts_with("fs.")
        .then_some(&wrapper.path_map),
      KernelTransport::Local => None,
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
#[path = "host_requests_tests.rs"]
mod tests;
