use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_core::durable::loop_mode::loop_status;
use eukhe_core::durable::EukheSession;
use eukhe_durable::harness::types::ConversationAbortOptions;
use eukhe_durable::session::SessionResult;
use eukhe_types::budget::BudgetReport;
use eukhe_types::daemon::SessionEvent;
use eukhe_types::loop_mode::LoopStatus;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::error::RpcSessionError;
use super::event_pump::EventPump;
use super::reads::{is_busy, rpc_context};
use super::LineWriter;

#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct RpcEngineError(Box<dyn std::error::Error + Send + Sync>);

impl RpcEngineError {
  pub fn new(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
    Self(error.into())
  }
}

pub struct RpcEngineHandle {
  pub session: Arc<EukheSession>,
  pub session_lease: Option<crate::lease::SessionLease>,
}

pub enum RpcEngineRequest {
  Startup,
  New {
    cwd: Option<PathBuf>,
  },
  Open {
    session_path: PathBuf,
    reuse_lease: bool,
  },
}

pub type RpcEngineFactory = Arc<
  dyn Fn(
      RpcEngineRequest,
    ) -> Pin<Box<dyn Future<Output = Result<RpcEngineHandle, RpcEngineError>> + Send>>
    + Send
    + Sync,
>;

#[derive(Clone)]
pub(crate) struct ConnectionOutputs {
  buffer: Arc<Mutex<Option<Vec<Value>>>>,
  writer: LineWriter,
}

impl ConnectionOutputs {
  pub(crate) fn new(writer: LineWriter) -> Self {
    Self {
      buffer: Arc::new(Mutex::new(None)),
      writer,
    }
  }

  fn buffer(&self) -> std::sync::MutexGuard<'_, Option<Vec<Value>>> {
    self.buffer.lock().unwrap_or_else(PoisonError::into_inner)
  }

  pub(crate) fn arm(&self) {
    let mut buffer = self.buffer();
    if buffer.is_none() {
      *buffer = Some(Vec::new());
    }
  }

  pub(crate) fn flush(&self) {
    let mut buffer = self.buffer();
    for frame in buffer.take().unwrap_or_default() {
      self.writer.write(frame);
    }
  }

  pub(crate) fn write(&self, frame: Value) {
    self.write_all(vec![frame]);
  }

  pub(crate) fn write_all(&self, frames: Vec<Value>) {
    if frames.is_empty() {
      return;
    }
    let mut buffer = self.buffer();
    match buffer.as_mut() {
      Some(buffered) => buffered.extend(frames),
      None => {
        for frame in frames {
          self.writer.write(frame);
        }
      }
    }
  }

  pub(crate) fn write_events(&self, events: impl IntoIterator<Item = SessionEvent>) {
    let frames = events
      .into_iter()
      .filter_map(|event| match serde_json::to_value(&event) {
        Ok(frame) => Some(frame),
        Err(error) => {
          eprintln!("eukhe rpc: dropped a session event that does not serialize: {error}");
          None
        }
      })
      .collect();
    self.write_all(frames);
  }
}

pub struct RpcSession {
  handle: tokio::sync::RwLock<RpcEngineHandle>,
  outputs: ConnectionOutputs,
  factory: RpcEngineFactory,
  pump: tokio::sync::Mutex<Option<EventPump>>,
  last_loop: Arc<Mutex<LoopStatus>>,
  last_budget: Arc<Mutex<Option<BudgetReport>>>,
  replacement: tokio::sync::Mutex<()>,
  signal_shutdown: CancellationToken,
}

impl RpcSession {
  /// # Errors
  pub(crate) async fn start(
    factory: RpcEngineFactory,
    outputs: ConnectionOutputs,
  ) -> Result<Self, RpcSessionError> {
    let handle = factory(RpcEngineRequest::Startup).await?;
    let cx = rpc_context();
    let initial_loop =
      loop_status(handle.session.harness(), handle.session.main().id(), &cx).await?;
    let last_loop = Arc::new(Mutex::new(initial_loop));
    let last_budget = Arc::new(Mutex::new(None));
    let pump = EventPump::attach(&handle.session, &outputs, &last_loop, &last_budget, &cx).await?;
    Ok(Self {
      handle: tokio::sync::RwLock::new(handle),
      outputs,
      factory,
      pump: tokio::sync::Mutex::new(Some(pump)),
      last_loop,
      last_budget,
      replacement: tokio::sync::Mutex::new(()),
      signal_shutdown: CancellationToken::new(),
    })
  }

  pub async fn handle(&self) -> tokio::sync::RwLockReadGuard<'_, RpcEngineHandle> {
    self.handle.read().await
  }

  pub async fn session(&self) -> Arc<EukheSession> {
    Arc::clone(&self.handle.read().await.session)
  }

  pub(crate) fn outputs(&self) -> &ConnectionOutputs {
    &self.outputs
  }

  /// # Errors
  pub(crate) async fn reattach_pump(&self, session: &EukheSession) -> SessionResult<()> {
    let pump = EventPump::attach(
      session,
      &self.outputs,
      &self.last_loop,
      &self.last_budget,
      &rpc_context(),
    )
    .await?;
    let previous = self.pump.lock().await.replace(pump);
    if let Some(previous) = previous {
      previous.stop().await;
    }
    Ok(())
  }

  pub async fn replacement_lease(&self) -> tokio::sync::MutexGuard<'_, ()> {
    self.replacement.lock().await
  }

  pub fn fire_shutdown(&self) {
    self.signal_shutdown.cancel();
  }

  /// # Errors
  pub async fn replace_locked(&self, request: RpcEngineRequest) -> Result<(), RpcSessionError> {
    if self.signal_shutdown.is_cancelled() {
      return Err(RpcSessionError::SignalExitInProgress);
    }
    let cx = rpc_context();
    let mut request = request;
    {
      let main = self.session().await.main();
      let settled = tokio::select! {
          settled = main.wait_for_idle(&cx) => settled,
          () = self.signal_shutdown.cancelled() => {
              return Err(RpcSessionError::SignalExitInProgress);
          }
      };
      settled?;
    }
    let mut handle = tokio::select! {
        guard = self.handle.write() => guard,
        () = self.signal_shutdown.cancelled() => {
            return Err(RpcSessionError::SignalExitInProgress);
        }
    };
    let mut adopted_lease = None;
    if let RpcEngineRequest::Open {
      session_path,
      reuse_lease,
    } = &mut request
    {
      let canonical = crate::lease::canonical_session_path(session_path);
      let same_path = handle
        .session_lease
        .as_ref()
        .is_some_and(|lease| lease.session_path == canonical);
      if same_path {
        adopted_lease = handle.session_lease.take();
        *reuse_lease = true;
      }
    }
    let built = tokio::select! {
        built = (self.factory)(request) => built.map_err(RpcSessionError::Engine),
        () = self.signal_shutdown.cancelled() => Err(RpcSessionError::SignalExitInProgress),
    };
    let mut replacement = match built {
      Ok(replacement) => replacement,
      Err(error) => {
        let slot = handle.session_lease.take();
        handle.session_lease = slot.or_else(|| adopted_lease.take());
        return Err(error);
      }
    };
    let pump = match EventPump::attach(
      &replacement.session,
      &self.outputs,
      &self.last_loop,
      &self.last_budget,
      &cx,
    )
    .await
    {
      Ok(pump) => pump,
      Err(error) => {
        close_session(&replacement.session).await;
        let slot = handle.session_lease.take();
        handle.session_lease = slot.or_else(|| adopted_lease.take());
        return Err(error.into());
      }
    };
    handle.session.deps().begin_close().await;
    let old_main = handle.session.main();
    if !matches!(
      is_busy(handle.session.harness(), old_main.id(), &cx).await,
      Ok(false)
    ) {
      if let Err(error) = old_main
        .abort(ConversationAbortOptions::default(), &cx)
        .await
      {
        eprintln!("eukhe-daemon: rpc replacement abort failed: {error}");
      }
    }
    let previous = self.pump.lock().await.replace(pump);
    if let Some(previous) = previous {
      previous.stop().await;
    }
    close_session(&handle.session).await;
    let replacement_lease = replacement.session_lease.take();
    replacement.session_lease = adopted_lease.take().or(replacement_lease);
    *handle = replacement;
    Ok(())
  }

  /// # Errors
  pub async fn replace(&self, request: RpcEngineRequest) -> Result<(), RpcSessionError> {
    let _lease = self.replacement.lock().await;
    self.replace_locked(request).await
  }

  /// # Errors
  pub async fn abort(&self) -> SessionResult<()> {
    let session = self.session().await;
    let main = session.main();
    let cx = rpc_context();
    eukhe_core::durable::loop_mode::interrupt_loop(session.harness(), &main, &cx).await?;
    main.abort(ConversationAbortOptions::default(), &cx).await
  }

  pub async fn dispose(&self) {
    let session = self.session().await;
    if let Err(error) = session.main().wait_for_idle(&rpc_context()).await {
      eprintln!("eukhe-daemon: rpc settle failed: {error}");
    }
    if let Some(pump) = self.pump.lock().await.take() {
      pump.stop().await;
    }
    close_session(&session).await;
  }
}

async fn close_session(session: &EukheSession) {
  if let Err(error) = session.close(&rpc_context()).await {
    eprintln!("eukhe-daemon: rpc session close failed: {error}");
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  fn written(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Value>) -> Vec<Value> {
    let mut frames = Vec::new();
    while let Ok(frame) = rx.try_recv() {
      frames.push(frame);
    }
    frames
  }

  #[tokio::test]
  async fn armed_outputs_buffer_until_the_flush() {
    let (writer, mut rx) = LineWriter::channel();
    let outputs = ConnectionOutputs::new(writer.clone());
    outputs.write(json!({ "n": 1 }));
    outputs.arm();
    outputs.write_all(vec![json!({ "n": 2 }), json!({ "n": 3 })]);
    writer.write(json!({ "response": true }));
    outputs.flush();
    outputs.write(json!({ "n": 4 }));
    assert_eq!(
      written(&mut rx),
      vec![
        json!({ "n": 1 }),
        json!({ "response": true }),
        json!({ "n": 2 }),
        json!({ "n": 3 }),
        json!({ "n": 4 }),
      ]
    );
  }
}
