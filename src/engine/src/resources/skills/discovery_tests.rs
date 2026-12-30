use super::super::frontmatter::parse_frontmatter;
use super::*;

/// Every skill file or ignore rule that fails is a diagnostic with its
/// path and the error text. Before, the unreadable ignore file, the bad rule,
/// the invalid frontmatter, and the dangling link were dropped without
/// a word.
#[cfg(unix)]
#[test]
fn reports_each_skill_file_and_ignore_rule_that_fails() {
  let tmp = tempfile::tempdir().unwrap();
  let root = tmp.path();
  let skill = |name: &str, content: &[u8]| {
    std::fs::create_dir_all(root.join(name)).unwrap();
    std::fs::write(root.join(name).join("SKILL.md"), content).unwrap();
  };
  skill(
    "good",
    b"---\nname: good\ndescription: A good skill\n---\nbody",
  );
  skill("binary", &[0xff, 0xfe, 0x00]);
  let malformed = "---\nname: malformed\ndescription: [x\n---\nbody";
  skill("malformed", malformed.as_bytes());
  std::fs::create_dir_all(root.join("dangling")).unwrap();
  std::os::unix::fs::symlink(root.join("gone.md"), root.join("dangling").join("SKILL.md")).unwrap();
  std::fs::write(root.join(".ignore"), "a{b\n").unwrap();
  std::fs::create_dir_all(root.join("sub")).unwrap();
  std::fs::write(root.join("sub").join(".gitignore"), [0xff, 0xfe]).unwrap();

  let result = load_skills_from_dir(root, "user");
  let names: Vec<&str> = result.skills.iter().map(|s| s.name.as_str()).collect();
  assert_eq!(names, ["good"]);
  let warning = |path: PathBuf, message: String| ResourceDiagnostic::Warning {
    message,
    path: Some(path.display().to_string()),
  };
  let rule_error = GitignoreBuilder::new(root)
    .add_line(None, "a{b")
    .unwrap_err()
    .to_string();
  let mut diagnostics = result.diagnostics;
  diagnostics.sort_by_key(|diagnostic| format!("{diagnostic:?}"));
  let mut expected = vec![
    warning(
      root.join(".ignore"),
      format!("ignore rule \"a{{b\" not used: {rule_error}"),
    ),
    warning(
      root.join("sub").join(".gitignore"),
      "ignore file not read: stream did not contain valid UTF-8".to_owned(),
    ),
    warning(
      root.join("binary").join("SKILL.md"),
      "stream did not contain valid UTF-8".to_owned(),
    ),
    warning(
      root.join("malformed").join("SKILL.md"),
      parse_frontmatter(malformed).unwrap_err().to_string(),
    ),
    warning(
      root.join("dangling").join("SKILL.md"),
      "skill file not read: No such file or directory (os error 2)".to_owned(),
    ),
  ];
  expected.sort_by_key(|diagnostic| format!("{diagnostic:?}"));
  assert_eq!(diagnostics, expected);
}
