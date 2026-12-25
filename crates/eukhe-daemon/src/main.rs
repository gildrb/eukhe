use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{anyhow, Context as _, Result};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> Result<ExitCode> {
  eukhe_core::platform::process::enter_requested_session().context("start a new session")?;
  eukhe_core::platform::process::claim_startup_stderr();
  eukhe_daemon::platform::take_allocator_options();
  let worker_process = std::env::args().nth(1).as_deref() == Some("worker");
  let mut builder = tokio::runtime::Builder::new_multi_thread();
  if worker_process {
    builder.worker_threads(eukhe_daemon::worker::WORKER_RUNTIME_THREADS);
  }
  builder
    .enable_all()
    .build()
    .context("start the async runtime")?
    .block_on(run())
}

async fn run() -> Result<ExitCode> {
  let mut args = std::env::args().skip(1);
  let command = args.next().unwrap_or_else(|| {
    eprintln!("usage: eukhe-daemon <supervisor|worker|tiny-worker> [options]");
    std::process::exit(2);
  });
  match command.as_str() {
    "supervisor" => {
      let mut socket_path = None;
      let mut agent_dir = None;
      let mut args = args.peekable();
      while let Some(arg) = args.next() {
        match arg.as_str() {
          "--socket" => socket_path = args.next().map(PathBuf::from),
          "--agent-dir" => agent_dir = args.next().map(PathBuf::from),
          other => return Err(anyhow!("unknown supervisor option: {other}")),
        }
      }
      let agent_dir = if let Some(dir) = agent_dir {
        dir
      } else {
        eukhe_daemon::paths::agent_dir()?
      };
      let options = eukhe_daemon::supervisor::SupervisorOptions {
        socket_path: socket_path
          .unwrap_or_else(eukhe_types::platform::daemon_socket::default_daemon_socket_path),
        agent_dir,
      };
      eukhe_daemon::supervisor::run_supervisor(options)
        .await
        .map(|()| ExitCode::SUCCESS)
    }
    "worker" => eukhe_daemon::worker::run_worker()
      .await
      .map(|()| ExitCode::SUCCESS),
    // The shared worker of one tiny model (spawned by the tiny client,
    // never by hand), with the ONNX engine.
    "tiny-worker" => {
      let args: Vec<String> = args.collect();
      Ok(eukhe_tiny::run_worker(&args, eukhe_tiny_onnx::open).await)
    }
    other => Err(anyhow!(
      "unknown command: {other} (expected supervisor|worker|tiny-worker)"
    )),
  }
}
