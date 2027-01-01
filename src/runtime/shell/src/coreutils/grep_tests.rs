use super::super::{captured, Output};

fn argv(words: &[&str]) -> Vec<String> {
  words.iter().map(ToString::to_string).collect()
}

#[test]
fn grep_matches_like_gnu_grep() {
  let dir = tempfile::tempdir().unwrap();
  std::fs::create_dir(dir.path().join("d")).unwrap();
  std::fs::write(dir.path().join("d/a"), "foo(1)\nbar\nFoo\n").unwrap();
  std::fs::write(dir.path().join("d/b"), "nothing\n").unwrap();
  let cases: Vec<(&[&str], &[u8])> = vec![
    (&["grep", "-n", "foo(1)", "d/a"], b""),
    (&["grep", "-ic", "foo", "d/a", "d/b"], b""),
    (&["grep", "-n", "foo"], b"foo\xff\r\nfoo\x80"),
    (&["grep", "-c", "foo"], b"foo\xff\r\nfoo\x80"),
    (&["grep", "-r", "-l", "o", "d"], b""),
    (&["grep", "-v", "\\(ba\\)\\+"], b"bar\nbaz\nqux\n"),
    (&["grep", "-E", "-x", "ba(r|z)"], b"bar\nbaz\nqux\n"),
    (&["grep", "zzz", "d/a", "d/missing"], b""),
    (&["grep", "-o", "x"], b""),
  ];
  let got: Vec<Option<Output>> = cases
    .iter()
    .map(|(words, stdin)| captured(&argv(words), dir.path(), stdin))
    .collect();
  let ok = |text: &str| {
    Some(Output {
      stdout: text.as_bytes().to_vec(),
      ..Output::default()
    })
  };
  assert_eq!(
    got,
    vec![
      ok("1:foo(1)\n"),
      ok("d/a:2\nd/b:0\n"),
      ok("1:foo\u{fffd}\r\n2:foo\u{fffd}\n"),
      ok("2\n"),
      ok("d/a\nd/b\n"),
      ok("qux\n"),
      ok("bar\nbaz\n"),
      Some(Output {
        stderr: b"grep: d/missing: No such file or directory\n".to_vec(),
        status: 2,
        ..Output::default()
      }),
      None,
    ]
  );
}

#[test]
fn recursive_grep_follows_operand_links_but_not_workspace_aliases() {
  use std::os::unix::fs::symlink;

  let dir = tempfile::tempdir().unwrap();
  let cwd = dir.path();
  let tree = cwd.join("tree");
  std::fs::create_dir(&tree).unwrap();
  std::fs::write(tree.join("a"), "hit\n").unwrap();
  symlink("tree", cwd.join("root")).unwrap();
  symlink("a", tree.join("alias")).unwrap();
  symlink(".", tree.join("loop")).unwrap();
  symlink("missing", tree.join("z")).unwrap();
  let search = |flags, path| captured(&argv(&["grep", flags, "hit", path]), cwd, b"").unwrap();
  assert_eq!(
    search("-rn", "./root"),
    Output {
      stdout: b"./root/a:1:hit\n".to_vec(),
      ..Output::default()
    }
  );
  assert_eq!(
    search("-Rl", "root"),
    Output {
      stdout: b"root/a\nroot/alias\n".to_vec(),
      stderr: b"grep: root/loop: warning: recursive directory loop\ngrep: root/z: No such file or directory\n".to_vec(),
      status: 2,
    }
  );
  assert_eq!(search("-Rq", "root"), Output::default());
}

#[test]
fn cancelled_walk_stops_before_reading_the_next_file() {
  use std::cell::Cell;
  use std::ops::ControlFlow::{Break, Continue};

  let dir = tempfile::tempdir().unwrap();
  let cwd = dir.path();
  for name in ["b", "a"] {
    std::fs::write(cwd.join(name), "miss\n").unwrap();
  }
  let cancelled = Cell::new(false);
  let mut files = Vec::new();
  let status = super::walk(&["."], cwd, Some('r'), &|| cancelled.get(), |name, _| {
    files.push(name.to_owned());
    cancelled.set(true);
    Continue(())
  });
  assert_eq!(status, Break(130));
  assert_eq!(files, ["./a"]);
}

#[test]
fn oversized_record_fails_without_losing_matches_in_later_files() {
  let dir = tempfile::tempdir().unwrap();
  let cwd = dir.path();
  std::fs::File::create(cwd.join("giant"))
    .unwrap()
    .set_len((super::LINE_BUFFER_LIMIT * 2) as u64)
    .unwrap();
  std::fs::write(cwd.join("small"), "match\n").unwrap();
  let got = captured(&argv(&["grep", "-l", "match", "giant", "small"]), cwd, b"").unwrap();
  assert_eq!(got.status, 2);
  assert!(got.stderr.starts_with(b"grep: giant: "));
  assert_eq!(got.stdout, b"small\n");
}

#[test]
fn recursive_sort_bounds_live_ancestors_and_recovers_for_siblings() {
  use super::{tree, DirectoryBudget, Input};
  use std::ops::ControlFlow::Continue;

  let dir = tempfile::tempdir().unwrap();
  let cwd = dir.path();
  for path in ["a/y", "a/x", "b/z", "c"] {
    let path = cwd.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "hit").unwrap();
  }
  for (entries, bytes) in [(4, 100), (100, 4)] {
    let mut seen = Vec::new();
    let status = tree(
      cwd,
      false,
      DirectoryBudget { entries, bytes },
      &|| false,
      |path, input| {
        let failed = match input {
          Input::Error(error) => {
            assert!(error.to_string().contains("too many directory entries"));
            true
          }
          Input::File(_) => false,
          _ => panic!("unexpected tree entry"),
        };
        seen.push((path.strip_prefix(cwd).unwrap().to_path_buf(), failed));
        Continue(())
      },
    );
    assert_eq!(status, Continue(()));
    assert_eq!(
      seen,
      [
        ("a".into(), true),
        ("b/z".into(), false),
        ("c".into(), false)
      ]
    );
  }
}
