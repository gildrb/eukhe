use super::*;

#[test]
fn a_diff_gives_the_new_lines_of_each_changed_file() {
  let diff = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -3 +3 @@\n-x\n+y\n@@ -10,0 +11,2 @@\n+p\n+q\ndiff --git a/gone.py b/gone.py\n--- a/gone.py\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-a\n-b\ndiff --git a/b.py b/b.py\n--- a/b.py\n+++ b/b.py\n@@ -4,2 +3,0 @@\n-a\n-b\n";
  assert_eq!(
    hunks(diff).expect("hunks"),
    vec![Changed {
      path: "src/a.rs".to_owned(),
      lines: Some(vec![3..4, 11..13]),
    }]
  );
}

#[test]
fn the_task_s_lines_are_those_since_the_baseline_and_the_untracked_files() {
  let dir = tempfile::tempdir().expect("dir");
  let root = dir.path();
  let git_in = |args: &[&str]| {
    let status = std::process::Command::new("git")
      .args(args)
      .current_dir(root)
      .env("GIT_AUTHOR_NAME", "t")
      .env("GIT_AUTHOR_EMAIL", "t@t")
      .env("GIT_COMMITTER_NAME", "t")
      .env("GIT_COMMITTER_EMAIL", "t@t")
      .status()
      .expect("git");
    assert!(status.success(), "{args:?}");
  };
  git_in(&["init", "-q"]);
  std::fs::write(root.join("lib.py"), "a = 1\nb = 2\nc = 3\n").expect("write");
  git_in(&["add", "."]);
  git_in(&["-c", "commit.gpgsign=false", "commit", "-q", "-m", "base"]);
  let base = git(root, &["rev-parse", "HEAD"]).expect("head");
  let base = String::from_utf8_lossy(&base).trim().to_owned();
  std::fs::write(root.join("lib.py"), "a = 1\nb = 20\nc = 3\nd = 4\n").expect("write");
  // A commit made during the task still counts.
  git_in(&["-c", "commit.gpgsign=false", "commit", "-q", "-am", "task"]);
  std::fs::write(root.join("new.py"), "x = 1\ny = 2\n").expect("write");
  assert_eq!(
    changed_lines(root, Some(&base)),
    Ok(vec![
      Changed {
        path: "lib.py".to_owned(),
        lines: Some(vec![2..3, 4..5]),
      },
      Changed {
        path: "new.py".to_owned(),
        lines: None,
      },
    ])
  );
  let plain = tempfile::tempdir().expect("dir");
  assert_eq!(
    changed_lines(plain.path(), None),
    Err(Unknown::NoRepository)
  );
}

#[test]
fn huge_ranges_are_not_expanded_or_silently_clipped() {
  let changes = hunks("+++ b/a.rs\n@@ -0,0 +1,4000000000 @@\n").expect("range");
  assert_eq!(
    changes[0]
      .lines
      .as_deref()
      .and_then(|ranges| ranges.first()),
    Some(&(1..4_000_000_001))
  );
  assert!(hunks("+++ b/a.rs\n@@ -0,0 +1,4294967295 @@\n").is_err());
}
