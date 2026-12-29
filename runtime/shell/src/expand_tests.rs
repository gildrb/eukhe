use super::*;
use crate::parse::parse;

/// The fields of every word of the script's first command.
fn expand(script: &str, scope: &Scope<'_>) -> Vec<String> {
  let list = parse(script).unwrap();
  list[0].commands[0]
    .words
    .iter()
    .flat_map(|word| scope.fields(word))
    .collect()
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
