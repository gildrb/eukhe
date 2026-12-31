use super::*;

/// The judge's answer is its reply's first word; anything else is
/// unreadable, never a pass.
#[test]
fn a_judges_answer_is_its_first_word() {
  let text = |reply: &str| read_answer(&JudgeReply::Text(reply.to_owned()));
  assert_eq!(
    [
      text("PASS\nThe tests ran green."),
      text("  pass."),
      text("FAIL: the output shows 2 failures"),
      text("Fail"),
      text("PASSING is not shown"),
      text("The condition holds. PASS"),
      text(""),
      read_answer(&JudgeReply::Unavailable("no model".to_owned())),
      read_answer(&JudgeReply::Stopped),
    ],
    [
      Answer::Yes,
      Answer::Yes,
      Answer::No,
      Answer::No,
      Answer::Unreadable,
      Answer::Unreadable,
      Answer::Unreadable,
      Answer::Unavailable,
      Answer::Stopped,
    ]
  );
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
