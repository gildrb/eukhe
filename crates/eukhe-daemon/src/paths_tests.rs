use super::*;

#[test]
fn log_path_hashes_socket() {
  let path = daemon_log_path(Path::new("/tmp/eukhe-1/daemon.sock"), Path::new("/ad"));
  assert!(path.starts_with("/ad/logs"));
  assert!(path
    .file_name()
    .unwrap()
    .to_string_lossy()
    .contains("daemon.sock."));
  let other = daemon_log_path(Path::new("/tmp/eukhe-2/daemon.sock"), Path::new("/ad"));
  assert_ne!(path, other);
}
