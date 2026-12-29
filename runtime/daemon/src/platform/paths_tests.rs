use super::*;

#[test]
fn worker_socket_names_are_deterministic() {
  let supervisor = Path::new("/fixture/custom/d.sock");
  let a = worker_socket_path(supervisor, "0123456789abcdef");
  let b = worker_socket_path(supervisor, "fedcba9876543210");
  assert_ne!(a, b);
  // Only the first 12 id characters key the name.
  assert_eq!(a, worker_socket_path(supervisor, "0123456789abffff"));
}

/// A supervisor's worker endpoints live in ITS socket's directory,
/// never the per-user default socket dir: a daemon on a temp socket
/// keeps every endpoint under that temp dir.
#[test]
fn worker_sockets_sit_beside_the_supervisor_socket() {
  let supervisor = Path::new("/fixture/custom/d.sock");
  let key = hash_key("/fixture/custom/d.sock", 12);
  assert_eq!(
    worker_socket_path(supervisor, "0123456789abcdef"),
    PathBuf::from(format!("/fixture/custom/worker-{key}-0123456789ab.sock"))
  );
}
