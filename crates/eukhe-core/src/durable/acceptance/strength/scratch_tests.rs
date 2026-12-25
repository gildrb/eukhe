use super::*;

#[test]
fn a_scratch_copy_holds_the_sources_and_the_dependencies_and_goes_away() {
  let dir = tempfile::tempdir().expect("dir");
  let root = dir.path();
  let git_in = |args: &[&str]| {
    assert!(std::process::Command::new("git")
      .args(args)
      .current_dir(root)
      .status()
      .expect("git")
      .success());
  };
  git_in(&["init", "-q"]);
  std::fs::write(root.join(".gitignore"), "target/\nnode_modules/\n").expect("write");
  std::fs::create_dir_all(root.join("src")).expect("dir");
  std::fs::write(root.join("src/a.py"), "x = 1\n").expect("write");
  std::fs::create_dir_all(root.join("target")).expect("dir");
  std::fs::write(root.join("target/big.bin"), "build").expect("write");
  std::fs::create_dir_all(root.join("node_modules/dep")).expect("dir");
  std::fs::write(root.join("node_modules/dep/index.js"), "1").expect("write");
  let scratch = copy(root).expect("copy");
  let copied = scratch.root().to_path_buf();
  assert_eq!(
    (
      std::fs::read_to_string(copied.join("src/a.py")).ok(),
      std::fs::read_to_string(copied.join("node_modules/dep/index.js")).ok(),
      copied.join("target").exists(),
      copied.join(".git").exists(),
    ),
    (
      Some("x = 1\n".to_owned()),
      Some("1".to_owned()),
      false,
      false
    )
  );
  drop(scratch);
  assert!(!copied.exists());
}
