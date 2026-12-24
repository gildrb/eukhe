use std::sync::Arc;
use tokio::signal::unix::{signal, Signal, SignalKind};

use crate::supervisor::Supervisor;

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
        std::process::exit(0);
      }
    }
  }
}

async fn recv_opt(stream: Option<&mut Signal>) {
  match stream {
    Some(stream) => {
      let _ = stream.recv().await;
    }
    None => std::future::pending::<()>().await,
  }
}
