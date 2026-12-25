use super::*;

fn write(path: &Path) {
  std::fs::create_dir_all(path.parent().expect("a parent")).expect("the directories");
  std::fs::write(path, "").expect("the file");
}

/// Ignore files of sibling directories, as a walk adds them: each
/// listing goes to the core with only the rules that can decide one of
/// its paths, and every answer is the one all the rules give. A root
/// rule, a nested `/` line (the unanchored directory name) and the
/// rules of a directory whose name is a glob are never left out.
#[test]
fn a_listing_gets_only_the_rules_that_can_decide_its_paths() {
  let dir = tempfile::tempdir().expect("a temp dir");
  let root = dir.path();
  let ignore = |dir: &str, text: &str| {
    std::fs::create_dir_all(root.join(dir)).expect("the directory");
    std::fs::write(root.join(dir).join(".gitignore"), text).expect("the ignore file");
  };
  ignore("", "*.tmp\n");
  ignore("a", "*.log\n!keep.log\nbuild/\n**/tmp\n/\n");
  ignore("a[b]", "*.md\n");
  ignore("c", "x/**\n");
  for file in [
    "a/one.log",
    "a/keep.log",
    "a/build/f",
    "a/tmp/f",
    "a/SKILL.md",
    "ab/one.md",
    "ab/two.tmp",
    "a[b]/two.md",
    "c/x/y",
    "c/x.md",
    "d/one.tmp",
    "d/a/two.md",
  ] {
    write(&root.join(file));
  }
  let mut matcher = IgnoreMatcher::new();
  matcher.add_rules(root, root);
  let mut ignored = Vec::new();
  let mut sent = Vec::new();
  for sub in ["a", "a[b]", "ab", "c", "c/x", "d", "d/a"] {
    let dir = root.join(sub);
    matcher.add_rules(&dir, root);
    let entries: Vec<(String, bool)> = read_entries_sorted(&dir)
      .into_iter()
      .filter(|entry| !entry.name.starts_with('.'))
      .map(|entry| (path_relative(root, &entry.path), classify(&entry.path).0))
      .collect();
    let every: Vec<IgnoreEntry<'_>> = entries
      .iter()
      .map(|(path, is_dir)| IgnoreEntry {
        path,
        is_dir: *is_dir,
      })
      .collect();
    let answers = matcher.ignored(&entries);
    assert_eq!(
      answers,
      expect_core(Entry::Glob, glob::ignored(&matcher.rules, &every)),
      "{sub}"
    );
    ignored.extend(
      entries
        .iter()
        .zip(answers)
        .filter(|(_, ignored)| *ignored)
        .map(|((path, _), _)| path.clone()),
    );
    sent.push((sub, matcher.deciding(&entries).len(), matcher.rules.len()));
  }
  // `a[b]/*.md` is a glob of `ab/`, so it ignores `ab/one.md`, not
  // `a[b]/two.md`; `a/`'s `/` line ignores every `a`.
  assert_eq!(
    ignored,
    [
      "a/build",
      "a/one.log",
      "a/tmp",
      "ab/one.md",
      "ab/two.tmp",
      "c/x/y",
      "d/a",
      "d/one.tmp",
    ]
  );
  // All 8 rules once `c/` is read; `c/x` gets the root's, `a/`'s `/`
  // line, `a[b]/`'s and `c/`'s.
  assert_eq!(
    sent,
    [
      ("a", 6, 6),
      ("a[b]", 3, 7),
      ("ab", 3, 7),
      ("c", 4, 8),
      ("c/x", 4, 8),
      ("d", 3, 8),
      ("d/a", 3, 8),
    ]
  );
}
