use super::*;

#[test]
fn only_a_single_verdict_on_the_first_line_decides_the_answer() {
  for reply in [
    "",
    "\nPASS",
    "pass",
    "  PASS.",
    "FAIL: the output shows 2 failures",
    "PASSING is not shown",
    "The condition holds. PASS",
    "PASS / FAIL",
    "PASS2",
    "PASS — not verified",
    "PASS\nThe result was mixed.\n FAIL ",
    "FAIL\nPASS",
    "PASS\r\nPASS",
  ] {
    assert_eq!(read_text_answer(reply), Answer::Unreadable, "{reply:?}");
  }
  assert_eq!(read_text_answer("PASS"), Answer::Yes);
  assert_eq!(read_text_answer("FAIL"), Answer::No);
  assert_eq!(
    read_text_answer(" PASS \r\nThe invalid input produced FAIL as required."),
    Answer::Yes
  );
  assert_eq!(
    read_text_answer("FAIL\nPASS was expected but not observed."),
    Answer::No
  );
  assert_eq!(
    read_answer(&JudgeReply::Unavailable("no model".to_owned())),
    Answer::Unavailable
  );
  assert_eq!(read_answer(&JudgeReply::Stopped), Answer::Stopped);
}

#[test]
fn protected_file_checks_include_the_tail_after_full_buffers() {
  use sha2::{Digest, Sha256};

  let root = tempfile::tempdir().unwrap();
  let path = root.path().join("fixture");
  let mut bytes = vec![0xff; 128 * 1024 + 1];
  std::fs::write(&path, &bytes).unwrap();
  let files = protect(root.path(), &["fixture".to_owned()]).unwrap();
  assert_eq!(
    files[0].sha256,
    Some(format!("{:x}", Sha256::digest(&bytes)))
  );
  assert!(changed(root.path(), &files).is_none());
  bytes[128 * 1024] = 0;
  std::fs::write(path, bytes).unwrap();
  assert_eq!(changed(root.path(), &files), Some(&files[0]));
}

#[cfg(unix)]
#[test]
fn protection_rejects_non_regular_files_and_keeps_regular_files_usable() {
  use sha2::{Digest, Sha256};
  use std::os::unix::fs::symlink;
  use std::os::unix::net::UnixListener;

  let root = tempfile::tempdir().expect("tempdir");
  std::fs::write(root.path().join("check.py"), "print(1)\n").expect("write regular file");
  symlink("check.py", root.path().join("link.py")).expect("symlink to regular file");
  let listener = UnixListener::bind(root.path().join("socket")).expect("bind socket");

  let mut hasher = Sha256::new();
  hasher.update(b"print(1)\n");
  let hash = format!("{:x}", hasher.finalize());
  assert_eq!(
    protect(root.path(), &["check.py".to_owned(), "link.py".to_owned()])
      .expect("regular file and symlink to regular file remain usable"),
    vec![
      ProtectedFile {
        path: "check.py".to_owned(),
        sha256: Some(hash.clone())
      },
      ProtectedFile {
        path: "link.py".to_owned(),
        sha256: Some(hash)
      },
    ]
  );

  let socket = protect(root.path(), &["socket".to_owned()]).expect_err("socket rejected");
  assert!(
    socket
      .to_string()
      .contains("cannot protect socket: is a socket, not a regular file"),
    "{socket}"
  );
  let directory = protect(root.path(), &[".".to_owned()]).expect_err("directory rejected");
  assert!(
    directory
      .to_string()
      .contains("cannot protect .: is a directory"),
    "{directory}"
  );
  drop(listener);
}

#[test]
fn noisy_commands_cannot_displace_outcomes_or_workspace_sections() {
  let noise = "界".repeat(6000);
  let checks = (1..=63)
    .map(|i| {
      [
        format!("check-{i} {noise}"),
        format!(" result-{i};"),
        noise.clone(),
      ]
    })
    .collect();
  let runs = format!("{} newest failure", "界".repeat(16_000));
  let context = ["status", "diff", "commits", "files"].map(|name| format!("{name}: {noise}"));
  let evidence = assemble_evidence(
    Some(format!("children: {noise}")),
    checks,
    Some(runs.clone()),
    context.into(),
  )
  .expect("within check limit");
  assert!(evidence.contains(&runs));
  for i in 1..=63 {
    assert!(evidence.contains(&format!("check-{i} ")));
    assert!(evidence.contains(&format!(" result-{i};")));
  }
  for name in ["children", "status", "diff", "commits", "files"] {
    assert!(evidence.contains(&format!("{name}: 界")));
  }
  assert_eq!(evidence.chars().count(), 60_000);
}
