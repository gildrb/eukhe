mod allocator;
mod executable;
mod paths;

pub use allocator::{set_allocator_options, take_allocator_options};
pub(crate) use executable::worker_image;

#[cfg(test)]
pub(crate) use paths::SocketDir;
pub use paths::{check_daemon_socket_dir, worker_socket_path};
pub(crate) use paths::{prepare_socket_dir, worker_socket_prefix};

#[must_use]
pub fn control_runtime_builder() -> tokio::runtime::Builder {
  const MAX_CONTROL_THREADS: usize = 4;
  let mut builder = tokio::runtime::Builder::new_multi_thread();
  if std::env::var_os("TOKIO_WORKER_THREADS").is_none() {
    if let Ok(threads) = std::thread::available_parallelism() {
      builder.worker_threads(threads.get().min(MAX_CONTROL_THREADS));
    }
  }
  builder
}
