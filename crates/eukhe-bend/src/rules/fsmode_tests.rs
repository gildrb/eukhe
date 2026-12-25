use eukhe_types::platform::access::{PRIVATE_DIR_MODE, PRIVATE_FILE_MODE};

use super::*;

/// Each decision comes from the compiled core, and the private modes
/// eukhe-types holds as constants are the core's.
#[test]
fn the_local_access_decisions_come_from_the_compiled_core() {
  assert_eq!(
    (
      socket_dir(Node::Missing, 0, 1000, 0),
      socket_dir(Node::Dir, 1000, 1000, 0o755),
      socket_dir(Node::Dir, 1000, 1000, 0o720),
      peer_verdict(1000, 0),
      made_mode(Made::Dir),
      made_mode(Made::File),
      session_cwd(Some(""), Stat::Absent).expect("a short path"),
    ),
    (
      DirVerdict::Create(0o700),
      DirVerdict::Use,
      DirVerdict::Refuse(Why::Mode),
      PeerVerdict::Drop,
      PRIVATE_DIR_MODE,
      PRIVATE_FILE_MODE,
      Cwd::NeedsCwd,
    )
  );
}
