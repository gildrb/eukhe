use super::{is_newer, shell_word};
use std::path::Path;

#[test]
fn only_a_higher_version_is_newer() {
  let cases = [
    ("0.10.69", "0.10.70"),
    ("0.10.70", "0.10.70"),
    ("0.10.71", "0.10.70"),
    ("0.10.9", "0.10.10"),
    ("0.10.70", "0.11.0"),
    ("0.10.70-dev", "0.10.70"),
    ("0.10.70", "0.10.70-dev"),
  ]
  .map(|(running, latest)| is_newer(running, latest));
  assert_eq!(cases, [true, false, false, true, true, true, false]);
}

#[test]
fn a_path_with_a_space_is_quoted() {
  assert_eq!(
    [
      shell_word(Path::new("/home/u/.local/bin")),
      shell_word(Path::new("/home/u/my apps")),
    ],
    [
      "/home/u/.local/bin".to_string(),
      "'/home/u/my apps'".to_string()
    ]
  );
}
