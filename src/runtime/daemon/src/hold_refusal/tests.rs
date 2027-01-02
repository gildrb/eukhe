use super::*;
use eukhe_types::daemon::DaemonErrorInfo;

/// A hostile recorded id cannot escape the paste-safe commands: the
/// resume argument rides as one quoted shell word (control characters
/// collapse first), and a holder image carrying a newline never
/// reaches the kill line's comment.
#[test]
fn hostile_values_stay_paste_safe() {
  let hold = HoldIdentity {
    pid: Some(4242),
    active_session_id: Some("evil'; rm -rf ~".to_string()),
  };
  let message = refusal_for_flavor(
    HolderFlavor::ThisBuild,
    &hold,
    None,
    Some(std::path::Path::new("/bin/hold\ner")),
  );
  assert!(
    message.contains("(active in evil'; rm -rf ~)"),
    "the headline still names the id: {message}"
  );
  assert!(
    message.contains("--resume 'evil'\\''; rm -rf ~'"),
    "the id rides as one quoted word: {message}"
  );
  assert!(
    !message.contains("/bin/hold"),
    "the newline image never reaches a command line: {message}"
  );
  assert!(
    message.lines().any(|line| line == "  kill 4242"),
    "the newline image drops the kill annotation entirely: {message}"
  );

  let hold = HoldIdentity {
    pid: None,
    active_session_id: Some("li\nne".to_string()),
  };
  let message = refusal_for_flavor(HolderFlavor::ThisBuild, &hold, None, None);
  assert!(
    message.contains("--resume 'li ne'"),
    "control characters in the id collapse before quoting: {message}"
  );
}

/// The footer carries the session's name when the file resolves one
/// (a real session file), and falls back to the file path when the
/// holder recorded no session id.
#[test]
fn the_footer_reads_the_session_name_and_the_path_fallback() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let file = dir.path().join("session.jsonl");
  // One JSON object per line (JSONL): a line that continues onto
  // the next is an invalid entry the loader silently skips.
  std::fs::write(
            &file,
            concat!(
                "{\"type\":\"session\",\"version\":3,\"id\":\"sess01\",\"timestamp\":\"2026-09-24T00:00:00Z\",\"cwd\":\"/w\"}\n",
                "{\"type\":\"session_info\",\"id\":\"e1\",\"timestamp\":\"2026-09-24T00:00:01Z\",\"name\":\"lane work\"}\n"
            ),
        )
        .expect("write session file");
  let hold = HoldIdentity {
    pid: Some(4242),
    active_session_id: Some("ts01ab".to_string()),
  };
  let message = refusal_for_flavor(HolderFlavor::ThisBuild, &hold, Some(&file), None);
  assert!(
    message.ends_with("Session: ts01ab (lane work)"),
    "the footer names the session and its name: {message}"
  );

  let hold = HoldIdentity {
    pid: Some(4242),
    active_session_id: None,
  };
  let message = refusal_for_flavor(HolderFlavor::ThisBuild, &hold, Some(&file), None);
  assert!(
    message.ends_with(&format!("Session: {} (lane work)", file.display())),
    "without a holder id the footer names the file and its name: {message}"
  );

  // A persisted name with a newline cannot add footer lines: the
  // interpolation collapses control characters first.
  std::fs::write(
            &file,
            concat!(
                "{\"type\":\"session\",\"version\":3,\"id\":\"sess01\",\"timestamp\":\"2026-09-24T00:00:00Z\",\"cwd\":\"/w\"}\n",
                "{\"type\":\"session_info\",\"id\":\"e1\",\"timestamp\":\"2026-09-24T00:00:01Z\",\"name\":\"lane\\nwork\"}\n"
            ),
        )
        .expect("write session file");
  let hold = HoldIdentity {
    pid: Some(4242),
    active_session_id: Some("ts01ab".to_string()),
  };
  let message = refusal_for_flavor(HolderFlavor::ThisBuild, &hold, Some(&file), None);
  assert!(
    message.ends_with("Session: ts01ab (lane work)"),
    "a newline in the persisted name collapses to one footer line: {message}"
  );
}

#[test]
fn the_holder_classification_matrix() {
  let own = Path::new("/Users/k/.local/bin/eukhe");
  // This build's own exe: another window of it.
  assert_eq!(classify_from(Some(own), Some(own)), HolderFlavor::ThisBuild);
  // Another installed eukhe binary.
  assert_eq!(
    classify_from(Some(Path::new("/usr/local/bin/eukhe")), Some(own)),
    HolderFlavor::ThisBuild
  );
  // Linux /proc/<pid>/exe appends " (deleted)" for an unlinked image:
  // a daemon still running from a replaced binary keeps the claim.
  assert_eq!(
    classify_from(
      Some(Path::new("/Users/k/.local/bin/eukhe (deleted)")),
      Some(own)
    ),
    HolderFlavor::ThisBuild
  );
  assert_eq!(
    classify_from(
      Some(Path::new("/w/repo/target/release/eukhe-daemon")),
      Some(own)
    ),
    HolderFlavor::ThisBuild
  );
  for image in [
    "/w/repo/target/dev-opt/eukhe-daemon",
    "/tmp/build-out/debugging/eukhe-daemon (deleted)",
    "/usr/local/bin/eukhe-daemon",
  ] {
    assert_eq!(
      classify_from(Some(Path::new(image)), Some(own)),
      HolderFlavor::ThisBuild
    );
  }
  assert_eq!(
    classify_from(Some(Path::new("/w/repo/target/debug/less")), Some(own)),
    HolderFlavor::AnotherProcess
  );
  // A directory merely named `target` is no evidence.
  assert_eq!(
    classify_from(Some(Path::new("/srv/target/bin/less")), Some(own)),
    HolderFlavor::AnotherProcess
  );
  // Unresolvable or foreign: anonymous, never a wrong claim.
  assert_eq!(classify_from(None, Some(own)), HolderFlavor::AnotherProcess);
  assert_eq!(
    classify_from(Some(Path::new("/usr/bin/less")), Some(own)),
    HolderFlavor::AnotherProcess
  );
  assert_eq!(
    classify_from(Some(Path::new("/usr/local/bin/node")), Some(own)),
    HolderFlavor::AnotherProcess
  );
  let dev_own = Path::new("/tmp/build-out/debug/eukhe-daemon");
  assert_eq!(
    classify_from(
      Some(Path::new("/tmp/build-out/debug/deps/unrelated-1a2b")),
      Some(dev_own)
    ),
    HolderFlavor::AnotherProcess
  );
  assert_eq!(
    classify_from(Some(Path::new("/tmp/build-out/debug/less")), Some(dev_own)),
    HolderFlavor::AnotherProcess
  );
  assert_eq!(
    classify_from(
      Some(Path::new("/usr/local/bin/node")),
      Some(Path::new("/usr/local/bin/eukhe-daemon"))
    ),
    HolderFlavor::AnotherProcess
  );
}

/// The typed create response carries the refusal and the wire info;
/// untyped failures keep their raw text.
#[test]
fn the_create_failure_response_splits_typed_and_untyped() {
  let hold = SessionAlreadyActiveError {
    session_path: "/tmp/s.jsonl".to_string(),
    active_session_id: Some("rs01ab".to_string()),
    owner: "rs01ab".to_string(),
    holder_pid: Some(4242),
  };
  let response = crate::protocol::result_response(None, "create", Err(lease_failure(&hold.into())));
  assert!(!response.success);
  assert_eq!(response.command, "create");
  assert_eq!(
    response.error_info,
    Some(DaemonErrorInfo::SessionAlreadyActive {
      session_path: "/tmp/s.jsonl".to_string(),
      active_session_id: Some("rs01ab".to_string()),
    })
  );
  let message = response.error.expect("refusal text");
  assert!(
    message.starts_with("This session is currently open"),
    "{message}"
  );

  let raw = anyhow::anyhow!("corrupt session file");
  let response = crate::protocol::result_response(None, "create", Err(lease_failure(&raw)));
  assert_eq!(response.error.as_deref(), Some("corrupt session file"));
  assert_eq!(response.error_info, None);
}
