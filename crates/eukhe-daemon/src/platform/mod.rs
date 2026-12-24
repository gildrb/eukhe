mod allocator;
mod executable;
mod paths;

pub use allocator::{set_allocator_options, take_allocator_options};
pub(crate) use executable::worker_image;

#[cfg(test)]
pub(crate) use paths::SocketDir;
pub use paths::{check_daemon_socket_dir, socket_identity, worker_socket_path, SocketIdentity};
pub(crate) use paths::{prepare_socket_dir, worker_socket_prefix};
