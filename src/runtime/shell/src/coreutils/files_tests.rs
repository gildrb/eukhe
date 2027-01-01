use super::super::captured;
use super::*;

fn argv(words: &[&str]) -> Vec<String> {
  words.iter().map(ToString::to_string).collect()
}

fn stdout(text: &str) -> Output {
  Output {
    stdout: text.as_bytes().to_vec(),
    ..Output::default()
  }
}

#[test]
fn file_commands_change_the_tree_and_list_it() {
  let dir = tempfile::tempdir().unwrap();
  let cwd = dir.path();
  let steps: Vec<Option<Output>> = [
    &["mkdir", "-p", "a/b"][..],
    &["touch", "a/b/f", "g"],
    &["cp", "-r", "a", "c"],
    &["mv", "g", "a"],
    &["ls", "a", "c/b", "g"],
    &["rm", "a/b"],
    &["rm", "-rf", "a/b", "missing"],
    &["rmdir", "c"],
    &["ls", "-la"],
  ]
  .iter()
  .map(|words| captured(&argv(words), cwd, b""))
  .collect();
  assert_eq!(
    steps,
    vec![
      Some(Output::default()),
      Some(Output::default()),
      Some(Output::default()),
      Some(Output::default()),
      Some(Output {
        stdout: b"a:\nb\ng\n\nc/b:\nf\n".to_vec(),
        stderr: b"ls: cannot access 'g': No such file or directory\n".to_vec(),
        status: 2,
      }),
      Some(Output {
        stderr: b"rm: cannot remove 'a/b': Is a directory\n".to_vec(),
        status: 1,
        ..Output::default()
      }),
      Some(Output::default()),
      Some(Output {
        stderr: b"rmdir: failed to remove 'c': Directory not empty\n".to_vec(),
        status: 1,
        ..Output::default()
      }),
      None,
    ]
  );
  assert_eq!(
    captured(&argv(&["ls", "-a"]), cwd, b""),
    Some(stdout(".\n..\na\nc\n"))
  );
}

#[test]
fn ls_cancels_during_directory_collection() {
  let dir = tempfile::tempdir().unwrap();
  for name in ["a", "b", "c"] {
    std::fs::write(dir.path().join(name), "").unwrap();
  }
  let calls = std::cell::Cell::new(0);
  let mut stdout = Vec::new();
  let status = super::super::run(
    &argv(&["ls"]),
    dir.path(),
    &mut Io {
      stdin: &mut std::io::empty(),
      stdout: &mut stdout,
      stderr: &mut Vec::new(),
      cancelled: &|| {
        calls.set(calls.get() + 1);
        calls.get() >= 4
      },
    },
  );
  assert_eq!(status, Some(130));
  assert_eq!(stdout, b"");
}
