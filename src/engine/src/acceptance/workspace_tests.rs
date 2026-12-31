use std::process::Command;

use super::*;

/// The fingerprint of a plain directory moves with a file's content
/// change, a new file and a removed one, and stands when nothing
/// changed, a file rewritten with the same bytes included.
#[test]
fn a_directory_fingerprint_moves_with_every_file_change() {
  let dir = tempfile::tempdir().expect("tempdir");
  let first = fingerprint_blocking(dir.path());
  assert_eq!(first, fingerprint_blocking(dir.path()));
  std::fs::write(dir.path().join("a.txt"), "one").expect("write");
  let written = fingerprint_blocking(dir.path());
  assert_ne!(written, first);
  std::fs::write(dir.path().join("a.txt"), "one more").expect("write");
  let grown = fingerprint_blocking(dir.path());
  assert_ne!(grown, written);
  std::thread::sleep(std::time::Duration::from_millis(20));
  std::fs::write(dir.path().join("a.txt"), "one more").expect("write");
  assert_eq!(fingerprint_blocking(dir.path()), grown);
  std::fs::remove_file(dir.path().join("a.txt")).expect("remove");
  assert_eq!(fingerprint_blocking(dir.path()), first);
}

#[cfg(unix)]
#[test]
fn source_scan_follows_physical_parents_and_repo_creation() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path().join("project");
  let nested = root.join("src");
  std::fs::create_dir_all(&nested).unwrap();
  let link = dir.path().join("linked");
  std::os::unix::fs::symlink(&nested, &link).unwrap();
  std::fs::write(root.join(".gitignore"), "ignored.rs\n").unwrap();
  std::fs::write(nested.join("ignored.rs"), "ignored").unwrap();
  std::fs::write(nested.join("visible.rs"), "visible").unwrap();
  let plain = sources(&link, None);
  assert!(plain.contains_key("ignored.rs"));
  let metadata = dir.path().join("metadata");
  assert!(Command::new("git")
    .args(["init", "-q", "--separate-git-dir"])
    .arg(&metadata)
    .current_dir(&root)
    .status()
    .unwrap()
    .success());
  let tracked = sources(&link, None);
  assert!(!tracked.contains_key("ignored.rs"));
  assert_eq!(tracked.get("visible.rs"), plain.get("visible.rs"));
  assert_eq!(
    git(&metadata, &["rev-parse", "--git-dir"]).as_deref(),
    Some(b".\n".as_slice())
  );
  std::fs::remove_file(root.join(".git")).unwrap();
  assert_eq!(sources(&link, None), plain);
}

/// The fingerprint of a git workspace moves with a tracked edit and
/// with an untracked file's content, never with an ignored file.
#[test]
fn a_git_fingerprint_moves_with_tracked_and_untracked_changes() {
  let dir = tempfile::tempdir().expect("tempdir");
  let root = dir.path();
  let run = |args: &[&str]| {
    let status = Command::new("git")
      .args(args)
      .current_dir(root)
      .env("GIT_AUTHOR_NAME", "t")
      .env("GIT_AUTHOR_EMAIL", "t@t")
      .env("GIT_COMMITTER_NAME", "t")
      .env("GIT_COMMITTER_EMAIL", "t@t")
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .status()
      .expect("git runs");
    assert!(status.success(), "git {args:?}");
  };
  run(&["init", "-q"]);
  std::fs::write(root.join(".gitignore"), "ignored.txt\n").expect("write");
  std::fs::write(root.join("tracked.txt"), "v1").expect("write");
  run(&["add", "."]);
  run(&["commit", "-q", "-m", "init"]);
  let clean = fingerprint_blocking(root);
  std::fs::write(root.join("ignored.txt"), "noise").expect("write");
  assert_eq!(fingerprint_blocking(root), clean, "an ignored file");
  std::fs::write(root.join("tracked.txt"), "v2").expect("write");
  let edited = fingerprint_blocking(root);
  assert_ne!(edited, clean, "a tracked edit");
  std::fs::write(root.join("new.txt"), "a").expect("write");
  let untracked = fingerprint_blocking(root);
  assert_ne!(untracked, edited, "an untracked file");
  std::fs::write(root.join("new.txt"), "b").expect("write");
  assert_ne!(fingerprint_blocking(root), untracked, "its content");
}

/// The work a judge reads as committed: nothing outside git, before
/// the first commit and when nothing was committed since the baseline;
/// else the log since the baseline (every commit without one) and the
/// diff from it (from the empty tree without one) to `HEAD`.
#[test]
fn the_committed_work_is_the_log_and_the_diff_since_the_baseline() {
  let plain = tempfile::tempdir().expect("tempdir");
  assert_eq!(committed_blocking(plain.path(), None), None, "no git");
  let dir = tempfile::tempdir().expect("tempdir");
  let root = dir.path();
  let run = |args: &[&str]| {
    let status = Command::new("git")
      .args(args)
      .current_dir(root)
      .env("GIT_AUTHOR_NAME", "t")
      .env("GIT_AUTHOR_EMAIL", "t@t")
      .env("GIT_COMMITTER_NAME", "t")
      .env("GIT_COMMITTER_EMAIL", "t@t")
      .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
      .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .status()
      .expect("git runs");
    assert!(status.success(), "git {args:?}");
  };
  let commit = |message: &str| {
    run(&["add", "."]);
    run(&["-c", "commit.gpgsign=false", "commit", "-q", "-m", message]);
    String::from_utf8_lossy(&git(root, &["rev-parse", "HEAD"]).expect("a head"))
      .trim()
      .to_owned()
  };
  run(&["init", "-q", "-b", "main"]);
  assert_eq!(committed_blocking(root, None), None, "no commit yet");
  std::fs::write(root.join("a.txt"), "one\n").expect("write");
  let first = commit("first");
  assert_eq!(
    committed_blocking(root, Some(&first)),
    None,
    "nothing committed since"
  );
  std::fs::write(root.join("a.txt"), "two\n").expect("write");
  let second = commit("second");
  let log = |sha: &str, message: &str, file: &str| {
    format!(
                "commit {sha}{}\nAuthor: t <t@t>\nDate:   Thu Jan 1 00:00:00 2026 +0000\n\n    {message}\n\n a.txt | {file}",
                if sha == second { " (HEAD -> main)" } else { "" }
            )
  };
  let head = "Commits since the checks were set (`git log --stat`):";
  let diff = "Their changes (`git diff` from the commit the checks were set on to `HEAD`):";
  let index = |from: &str, to: &str| format!("diff --git a/a.txt b/a.txt\n{from}index {to}");
  assert_eq!(
            committed_blocking(root, Some(&first)),
            Some(format!(
                "{head}\n{}\n 1 file changed, 1 insertion(+), 1 deletion(-)\n\n{diff}\n{}\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-one\n+two",
                log(&second, "second", "2 +-"),
                index("", "5626abf..f719efd 100644")
            ))
        );
  assert_eq!(
            committed_blocking(root, None),
            Some(format!(
                "{head}\n{}\n 1 file changed, 1 insertion(+), 1 deletion(-)\n\n{}\n 1 file changed, 1 insertion(+)\n\n{diff}\n{}\n--- /dev/null\n+++ b/a.txt\n@@ -0,0 +1 @@\n+two",
                log(&second, "second", "2 +-"),
                log(&first, "first", "1 +"),
                index("new file mode 100644\n", "0000000..f719efd")
            ))
        );
}

#[cfg(unix)]
#[test]
fn a_non_utf8_untracked_file_is_hashed_by_its_exact_path() {
  use std::ffi::OsString;
  use std::os::unix::ffi::OsStringExt;

  let dir = tempfile::tempdir().expect("tempdir");
  let root = dir.path();
  let run = |args: &[&str]| {
    let status = Command::new("git")
      .args(args)
      .current_dir(root)
      .env("GIT_AUTHOR_NAME", "t")
      .env("GIT_AUTHOR_EMAIL", "t@t")
      .env("GIT_COMMITTER_NAME", "t")
      .env("GIT_COMMITTER_EMAIL", "t@t")
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .status()
      .expect("git runs");
    assert!(status.success(), "git {args:?}");
  };
  run(&["init", "-q"]);
  std::fs::write(root.join("tracked.txt"), "v1").expect("write");
  run(&["add", "."]);
  run(&["commit", "-q", "-m", "init"]);
  let path = root.join(OsString::from_vec(b"bad\xff.txt".to_vec()));
  std::fs::write(&path, "one").expect("write");
  let first = fingerprint_blocking(root);
  std::fs::write(&path, "two").expect("write");
  assert_ne!(fingerprint_blocking(root), first);
}

#[cfg(unix)]
#[test]
fn a_directory_fingerprint_distinguishes_non_utf8_names() {
  use std::ffi::OsString;
  use std::os::unix::ffi::OsStringExt;

  let dir = tempfile::tempdir().expect("tempdir");
  let root = dir.path();
  let from = root.join(OsString::from_vec(b"bad\xff.txt".to_vec()));
  let to = root.join(OsString::from_vec(b"bad\xfe.txt".to_vec()));
  std::fs::write(&from, "same").expect("write");
  let first = fingerprint_blocking(root);
  std::fs::rename(&from, &to).expect("rename");
  assert_ne!(fingerprint_blocking(root), first);
}
