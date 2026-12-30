use std::os::unix::fs::PermissionsExt as _;

/// A dir this uid owns with group/other write bits (a NAS home share
/// that reset its mode) is repaired to go-w before the verdict: the
/// bind proceeds and the dir ends private.
#[test]
fn an_owned_socket_dir_is_repaired_and_used() {
  let home = tempfile::tempdir().expect("tempdir");
  let run = home.path().join("open");
  std::fs::create_dir(&run).expect("dir");
  std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o777)).expect("chmod");
  eukhe_core::providers::local_transport::socket_dir::prepare_socket_dir(&run)
    .expect("the owned socket dir passes after the repair");
  let mode = std::fs::metadata(&run).expect("dir").permissions().mode() & 0o777;
  assert_eq!(
    mode, 0o755,
    "the repair stripped the group and other write bits"
  );
}
