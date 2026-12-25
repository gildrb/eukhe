use super::*;

#[test]
fn git_reserves_the_worktree_only_for_unbounded_mutations() {
  let tmp = tempfile::tempdir().unwrap();
  let root = tmp.path().canonicalize().unwrap();
  std::fs::create_dir(root.join(".git")).unwrap();
  std::fs::create_dir(root.join("sub")).unwrap();
  let claims = |command: &str| {
    let words: Vec<_> = command.split_whitespace().map(str::to_owned).collect();
    let mut out = Vec::new();
    let _ = collect(&root, &words, &mut out);
    out
  };
  for (command, files) in [
    ("cp -t sub input", &["sub/input"][..]),
    ("mv input sub", &["input", "sub/input"]),
    ("touch -r reference output", &["output"]),
    ("sed -i -e s/a/b/ output", &["output"]),
    ("sed -i -f script output", &["output"]),
    ("rm -- -file", &["-file"]),
    ("dd if=input of=output", &["output"]),
  ] {
    assert_eq!(
      claims(command),
      files.iter().map(|file| root.join(file)).collect::<Vec<_>>(),
      "{command}"
    );
  }
  for script in [
    "git -C sub reset --hard HEAD",
    "git -c color.ui=false -C sub clean -fd",
    "git clean -fd",
    "git checkout main",
    "git stash push -m save",
    "git stash pop",
    "git restore :/",
    "git add -A",
    "git add .",
    "git commit -am note",
  ] {
    assert_eq!(claims(script), [root.as_path()], "{script}");
  }
  for script in [
    "git -C sub restore -s HEAD -- file",
    "git checkout main -- sub/file",
    "git reset HEAD -- sub/file",
    "git stash push -m save -- sub/file",
    "git add -- sub/file",
    "git clean -f -- sub/file",
  ] {
    assert_eq!(claims(script), [root.join("sub/file")], "{script}");
  }
  for script in [
    "git status",
    "git diff -- sub/file",
    "git clean -ndx",
    "git stash list",
    "git add --dry-run -A",
  ] {
    assert!(claims(script).is_empty(), "{script}");
  }
}
