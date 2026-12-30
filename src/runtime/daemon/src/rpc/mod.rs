mod budget_commands;
pub mod commands;
pub mod error;
mod event_pump;
pub mod model_commands;
pub mod prompt_commands;
pub mod protocol;
mod reads;
pub mod session;
pub mod session_commands;
mod undo_commands;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use eukhe_core::acceptance::seed_acceptance;
use eukhe_core::orchestration::autonomous::config::AgentAutonomousConfig;
use eukhe_core::orchestration::autonomous::{autonomous_state, configure_autonomous};
use eukhe_durable::session::SessionResult;
use eukhe_types::acceptance::AcceptanceSeed;
use serde_json::Value;
use tokio::io::AsyncBufReadExt;

use error::RpcModeError;
use protocol::{ParsedLine, RpcCommand};
use reads::rpc_context;
use session::{ConnectionOutputs, RpcEngineFactory, RpcSession};

pub struct RpcOptions {
  pub engine_factory: RpcEngineFactory,
  pub autonomous_config: Option<AgentAutonomousConfig>,
  pub acceptance: Option<AcceptanceSeed>,
}

#[derive(Clone)]
pub struct LineWriter {
  tx: tokio::sync::mpsc::UnboundedSender<Value>,
  pending: Arc<AtomicUsize>,
}

impl LineWriter {
  fn spawn() -> Self {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let pending = Arc::new(AtomicUsize::new(0));
    let task_pending = Arc::clone(&pending);
    tokio::spawn(async move {
      use tokio::io::AsyncWriteExt;
      let mut stdout = tokio::io::stdout();
      while let Some(frame) = rx.recv().await {
        if let Ok(mut line) = serde_json::to_string(&frame) {
          line.push('\n');
          let _ = stdout.write_all(line.as_bytes()).await;
          let _ = stdout.flush().await;
        }
        task_pending.fetch_sub(1, Ordering::SeqCst);
      }
    });
    Self { tx, pending }
  }

  #[cfg(test)]
  pub(crate) fn channel() -> (Self, tokio::sync::mpsc::UnboundedReceiver<Value>) {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let writer = Self {
      tx,
      pending: Arc::new(AtomicUsize::new(0)),
    };
    (writer, rx)
  }

  pub fn write(&self, frame: Value) {
    self.pending.fetch_add(1, Ordering::SeqCst);
    if self.tx.send(frame).is_err() {
      self.pending.fetch_sub(1, Ordering::SeqCst);
    }
  }

  pub async fn drain(&self) {
    while self.pending.load(Ordering::SeqCst) > 0 {
      tokio::task::yield_now().await;
    }
  }

  pub async fn drain_bounded(&self) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while self.pending.load(Ordering::SeqCst) > 0 {
      if std::time::Instant::now() >= deadline {
        return;
      }
      tokio::task::yield_now().await;
    }
  }
}

const SIGTERM_EXIT: i32 = 143;
const SIGHUP_EXIT: i32 = 129;

fn exit_with(code: i32) -> ! {
  std::process::exit(code);
}

/// # Errors
pub async fn run_rpc_mode(options: RpcOptions) -> Result<i32, RpcModeError> {
  let writer = LineWriter::spawn();
  let session = RpcSession::start(
    options.engine_factory,
    ConnectionOutputs::new(writer.clone()),
  )
  .await
  .map_err(RpcModeError::Start)?;
  seed_startup_state(&session, options.autonomous_config, options.acceptance)
    .await
    .map_err(RpcModeError::Seed)?;
  let session = Arc::new(session);
  let state = Arc::new(commands::RpcState {
    session: Arc::clone(&session),
    writer: writer.clone(),
    model_ops: tokio::sync::Mutex::new(()),
    session_ops: tokio::sync::Mutex::new(()),
  });
  spawn_signal_handlers(&session, &writer);
  Ok(serve_stdin(state).await)
}

async fn seed_startup_state(
  session: &RpcSession,
  autonomous_config: Option<AgentAutonomousConfig>,
  acceptance: Option<AcceptanceSeed>,
) -> SessionResult<()> {
  let opened = session.session().await;
  let main = opened.main().id();
  let budget = opened.budget();
  let cx = rpc_context();
  if let Some(seed) = acceptance {
    seed_acceptance(opened.harness(), main, &seed, &opened.deps().cwd, &cx).await?;
  }
  if let Some(config) = autonomous_config {
    if !autonomous_state(opened.harness(), main, &cx).await?.enabled {
      configure_autonomous(
        opened.harness(),
        &budget,
        main,
        config,
        &opened.deps().cwd,
        &cx,
      )
      .await?;
    }
  }
  Ok(())
}

fn spawn_signal_handlers(session: &Arc<RpcSession>, writer: &LineWriter) {
  use tokio::signal::unix::{signal, SignalKind};
  for (kind, code) in [
    (SignalKind::terminate(), SIGTERM_EXIT),
    (SignalKind::hangup(), SIGHUP_EXIT),
  ] {
    let session = Arc::clone(session);
    let writer = writer.clone();
    tokio::spawn(async move {
      let Ok(mut stream) = signal(kind) else {
        return;
      };
      stream.recv().await;
      session.fire_shutdown();
      let _replacement = session.replacement_lease().await;
      if let Err(error) = session.abort().await {
        eprintln!("eukhe-daemon: rpc signal abort failed: {error}");
      }
      session.dispose().await;
      writer.drain_bounded().await;
      exit_with(code);
    });
  }
}

async fn serve_stdin(state: Arc<commands::RpcState>) -> i32 {
  let mut dispatch = Dispatch::default();
  let mut stdin = tokio::io::BufReader::new(tokio::io::stdin());
  let mut line = String::new();
  loop {
    line.clear();
    match stdin.read_line(&mut line).await {
      Ok(0) | Err(_) => break,
      Ok(_) => {}
    }
    if line.trim().is_empty() {
      continue;
    }
    match protocol::parse_line(&line) {
      ParsedLine::ParseError(response) => state.writer.write(response),
      ParsedLine::Command(command) => dispatch.submit(Arc::clone(&state), command),
    }
  }
  while dispatch.pending.join_next().await.is_some() {}
  state.session.dispose().await;
  state.writer.drain().await;
  0
}

#[derive(Default)]
struct Dispatch {
  input_tail: Option<tokio::sync::oneshot::Receiver<()>>,
  pending: tokio::task::JoinSet<()>,
}

impl Dispatch {
  fn submit(&mut self, state: Arc<commands::RpcState>, command: RpcCommand) {
    while let Some(done) = self.pending.try_join_next() {
      if let Err(error) = done {
        tracing::error!(%error, "RPC request did not complete");
      }
    }
    // A replacement must neither overtake queued input nor let later input
    // reach the old session. Reads and aborts still run while a turn is busy.
    if !matches!(
      command.command.as_str(),
      "prompt" | "steer" | "follow_up" | "new_session" | "switch_session" | "fork" | "clone"
    ) {
      self
        .pending
        .spawn(async move { dispatch_one(&state, command).await });
      return;
    }
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    let previous = self.input_tail.replace(done_rx);
    self.pending.spawn(async move {
      if let Some(previous) = previous {
        let _ = previous.await;
      }
      if command.command == "prompt" {
        let outputs = state.session.outputs();
        outputs.arm();
        dispatch_one(&state, command).await;
        outputs.flush();
      } else {
        dispatch_one(&state, command).await;
      }
      let _ = done_tx.send(());
    });
  }
}

async fn dispatch_one(state: &Arc<commands::RpcState>, command: RpcCommand) {
  let response = commands::handle_command(state, command).await;
  state.writer.write(response);
}
