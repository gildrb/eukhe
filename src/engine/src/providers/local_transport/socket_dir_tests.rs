use super::*;
use std::os::unix::fs::PermissionsExt;

fn prepared_mode(dir: &Path) -> u32 {
  match prepare_socket_dir(dir).expect("the socket dir passes") {
    SocketDir::Used | SocketDir::Created => {}
  }
  std::fs::metadata(dir)
    .expect("the dir exists")
    .permissions()
    .mode()
    & 0o777
}

#[test]
fn a_missing_dir_is_created_private() {
  let home = tempfile::tempdir().expect("tempdir");
  let dir = home.path().join("run");
  assert!(matches!(prepare_socket_dir(&dir), Ok(SocketDir::Created)));
  assert_eq!(prepared_mode(&dir), 0o700);
}

#[test]
fn a_private_dir_is_used_unchanged() {
  let home = tempfile::tempdir().expect("tempdir");
  let dir = home.path().join("run");
  std::fs::create_dir(&dir).expect("create");
  std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("set 0755");
  assert!(matches!(prepare_socket_dir(&dir), Ok(SocketDir::Used)));
  assert_eq!(prepared_mode(&dir), 0o755);
}

#[test]
fn an_owned_writable_dir_is_repaired_and_used() {
  let home = tempfile::tempdir().expect("tempdir");
  let dir = home.path().join("run");
  std::fs::create_dir(&dir).expect("create");
  std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).expect("set 0777");
  assert!(matches!(prepare_socket_dir(&dir), Ok(SocketDir::Used)));
  assert_eq!(prepared_mode(&dir), 0o755);
}

#[test]
fn a_symlink_is_refused() {
  let home = tempfile::tempdir().expect("tempdir");
  let target = home.path().join("real");
  std::fs::create_dir(&target).expect("create");
  let link = home.path().join("link");
  std::os::unix::fs::symlink(&target, &link).expect("symlink");
  let error = format!("{}", prepare_socket_dir(&link).expect_err("refused"));
  assert!(error.contains("symbolic link"), "{error}");
}
