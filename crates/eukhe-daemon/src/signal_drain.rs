use std::sync::Arc;
use tokio::signal::unix::{signal, Signal, SignalKind};

use crate::supervisor::Supervisor;

/// Install the SIGTERM/SIGINT handlers and return the drain loop that
/// serves them ([`Supervisor::run`] spawns it). Returns a loop that exits
/// immediately when neither handler could register: with no listener, the
/// signals keep their default disposition.
pub(crate) fn install(supervisor: Arc<Supervisor>) -> impl std::future::Future<Output = ()> + Send {
  let listen = |kind, name: &str| match signal(kind) {
    Ok(listener) => Some(listener),
    Err(error) => {
      supervisor.log_line(&format!(
                "signal drain could not install the {name} handler ({error}); {name} keeps the default disposition"
            ));
      None
    }
  };
  let mut terminate = listen(SignalKind::terminate(), "SIGTERM");
  let mut interrupt = listen(SignalKind::interrupt(), "SIGINT");
  async move {
    if terminate.is_none() && interrupt.is_none() {
      return;
    }
    loop {
      tokio::select! {
          () = recv_opt(terminate.as_mut()) => {}
          () = recv_opt(interrupt.as_mut()) => {}
      }
      if !supervisor.begin_signal_drain() {
        supervisor.log_line("received shutdown signal while already shutting down; forcing exit");
        // Forced exit skips teardown: a worker wedged in its settle
        // must not hold the operator's second demand hostage.
        std::process::exit(0);
      }
    }
  }
}

/// Wait on one optional signal stream: an absent stream (a registration
/// failure) parks forever instead of spinning the loop.
async fn recv_opt(stream: Option<&mut Signal>) {
  match stream {
    Some(stream) => {
      let _ = stream.recv().await;
    }
    None => std::future::pending::<()>().await,
  }
}
