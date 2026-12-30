use super::*;

#[test]
fn top_level_semicolons_split_outside_braces_and_escapes() {
  assert_eq!(
    split_top_level_semicolons("src/{one;two}.rs; tests/**/*.rs"),
    ["src/{one;two}.rs", " tests/**/*.rs"]
  );
  assert_eq!(split_top_level_semicolons(r"src/a\;b.rs"), [r"src/a\;b.rs"]);
}

#[test]
fn quoted_inputs_lose_one_quote_pair() {
  assert_eq!(
    [
      normalize_path_input(r#" "a b" "#),
      normalize_path_input("\""),
      normalize_path_input(" src ")
    ],
    ["a b", "\"", "src"]
  );
}

#[test]
fn display_paths_are_relative_inside_the_root_and_absolute_outside() {
  let root = Path::new("/work");
  assert_eq!(
    [
      workspace_relative(root, Path::new("/work/src/a.rs")).unwrap(),
      workspace_relative(root, Path::new("/elsewhere/b.rs")).unwrap(),
    ],
    ["src/a.rs", "/elsewhere/b.rs"]
  );
}
