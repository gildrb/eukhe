use super::*;
use crate::parse::parse;

/// The fields of every word of the script's first command.
fn expand(script: &str, scope: &Scope<'_>) -> Vec<String> {
  let list = parse(script).unwrap();
  scope
    .fields(&list[0].commands[0].words, &mut Budget::default())
    .unwrap()
}

#[test]
fn parameters_split_and_patterns_expand() {
  let dir = tempfile::tempdir().unwrap();
  for path in ["a.rs", "b.rs", ".hidden.rs", "src/c.rs", "src/d.txt"] {
    let path = dir.path().join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "").unwrap();
  }
  let vars = BTreeMap::from([
    ("HOME".to_string(), "/home/u".to_string()),
    ("TWO".to_string(), " x  y ".to_string()),
    ("EMPTY".to_string(), String::new()),
  ]);
  let scope = Scope {
    vars: &vars,
    status: 3,
    cwd: dir.path(),
  };
  assert_eq!(
    expand(
      "echo *.rs src/*.rs '*.rs' *.none a$TWO\"$TWO\" $EMPTY \"\" ~/k $? */c.rs",
      &scope
    ),
    vec![
      "echo",
      "a.rs",
      "b.rs",
      "src/c.rs",
      "*.rs",
      "*.none",
      "a",
      "x",
      "y",
      " x  y ",
      "",
      "/home/u/k",
      "3",
      "src/c.rs",
    ]
  );
}

#[test]
fn expansion_limits_apply_to_all_words_and_intermediate_aliases() {
  let dir = tempfile::tempdir().unwrap();
  for alias in ["a", "b"] {
    std::os::unix::fs::symlink(".", dir.path().join(alias)).unwrap();
  }
  let scope = Scope {
    vars: &BTreeMap::new(),
    status: 0,
    cwd: dir.path(),
  };
  let expand = |script, fields, bytes| {
    let list = parse(script).unwrap();
    scope.fields(&list[0].commands[0].words, &mut Budget { fields, bytes })
  };
  assert_eq!(expand("* *", 4, 4).unwrap(), ["a", "b", "a", "b"]);
  assert!(expand("* *", 3, 4).is_err());
  assert!(expand("* *", 4, 3).is_err());
  assert!(expand("*/*/*/missing", 7, 1000).is_err());
  assert!(expand("*/*/missing", 10, 20).is_err());
}
