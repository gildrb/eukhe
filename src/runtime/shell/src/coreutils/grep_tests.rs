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
